//! What is wiped or deleted is gone from the files of the store, which are read byte by
//! byte, also after the process was killed in the middle. Every content is made up.
use clip_daemon::{
    Config,
    backend::EntryTarget,
    history_store::{Erasures, HistoryStore, StorePolicy},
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

const CHILD_MODE: &str = "CLIP_ERASURE_CHILD";
const CHILD_ROOT: &str = "CLIP_ERASURE_ROOT";
const TIMEOUT: Duration = Duration::from_secs(60);
/// In rows with and without further pages, and in files.
const SIZES: [usize; 6] = [40, 900, 5000, 60_000, 70_000, 400_000];

fn open(directory: &Path) -> HistoryStore {
    open_leaving(directory, false)
}
fn open_leaving(directory: &Path, leave_deleted_bytes: bool) -> HistoryStore {
    let store = HistoryStore::open_configured(&Config {
        history: Some(directory.join("history.db")),
        leave_deleted_bytes,
        ..Config::default()
    })
    .unwrap();
    store
        .apply_policy(StorePolicy {
            admission: true,
            ..StorePolicy::default()
        })
        .unwrap();
    store
}
/// Wait until nothing is left to overwrite. Before that, the files must not be read: whoever
/// has them open is a reason to refuse.
fn settled(store: &HistoryStore) -> Erasures {
    let start = Instant::now();
    loop {
        let erasures = store.erasures().unwrap();
        if !erasures.waiting {
            return erasures;
        }
        assert!(start.elapsed() < TIMEOUT);
        thread::sleep(Duration::from_millis(5));
    }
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

#[test]
fn deleting_one_entry_or_some_leaves_no_byte_of_them() {
    let directory = tempfile::tempdir().unwrap();
    let store = open(directory.path());
    let mut entries = fill(&store, "text", 24);
    let digests: Vec<_> = entries
        .iter()
        .map(|it| Sha256::digest(store.get(&it.opaque_id, None).unwrap().bytes))
        .collect();
    let is_there = |n: usize| {
        let disk = on_disk(directory.path());
        [
            has(&disk, marker("text", n).as_bytes()),
            has(&disk, &digests[n]),
        ]
    };
    // One, small and large.
    for n in [23, 22, 0] {
        store.remove_many(&entries[n..=n]).unwrap();
        assert_eq!(settled(&store).refused, 0);
        assert_eq!(is_there(n), [false, false], "entry {n}");
        entries.remove(n);
    }
    // Some at once. The entries are now 1 to 21.
    store.remove_many(&entries[2..15]).unwrap();
    let erasures = settled(&store);
    assert_eq!((erasures.finished, erasures.refused), (4, 0));
    assert!(erasures.bytes > 100_000);
    for n in 1..=21 {
        let kept = !(3..16).contains(&n);
        assert_eq!(is_there(n), [kept, kept], "entry {n}");
    }
    for kept in entries[..2].iter().chain(&entries[15..]) {
        let revision = Some(kept.expected_revision);
        store.get(&kept.opaque_id, revision).unwrap();
    }
    assert_eq!(previews(&store).len(), 8);
    store.shutdown().unwrap();
}

/// An edit is a deletion of what was there before. What the limits push out was not deleted
/// by anyone, so it stays until something is, or until the store closes.
#[test]
fn replaced_contents_are_erased_and_evicted_ones_with_the_next_deletion_or_at_the_end() {
    for deletes in [true, false] {
        let directory = tempfile::tempdir().unwrap();
        let store = open(directory.path());
        let entries = fill(&store, "before", 6);
        for (n, entry) in entries.iter().enumerate().take(5) {
            let new = format!("the edited text {n}");
            let revision = entry.expected_revision;
            store
                .replace(&entry.opaque_id, revision, "text/plain", new.as_bytes())
                .unwrap();
        }
        settled(&store);
        let disk = on_disk(directory.path());
        for n in 0..6 {
            assert_eq!(has(&disk, marker("before", n).as_bytes()), n == 5);
        }
        store
            .apply_policy(StorePolicy {
                admission: true,
                max_entries: 6,
                ..StorePolicy::default()
            })
            .unwrap();
        let last = store.insert("text/plain", b"another one").unwrap();
        assert!(!settled(&store).waiting);
        let disk = on_disk(directory.path());
        assert!(has(&disk, b"the edited text 0"), "evicted, not yet erased");
        if deletes {
            store.remove_many(&[target(&last)]).unwrap();
            settled(&store);
        } else {
            store.shutdown().unwrap();
        }
        let disk = on_disk(directory.path());
        assert!(!has(&disk, b"the edited text 0"));
        assert!(has(&disk, b"the edited text 4"));
        store.shutdown().unwrap();
    }
}

/// The person who deletes gets the same answer, and nothing else suffers.
#[test]
fn a_refusal_is_counted_and_the_next_deletion_tries_again() {
    let directory = tempfile::tempdir().unwrap();
    let store = open(directory.path());
    let entries = fill(&store, "text", 12);
    let reader = File::open(directory.path().join("history.db")).unwrap();
    store.remove_many(&entries[..1]).unwrap();
    let erasures = settled(&store);
    assert_eq!((erasures.finished, erasures.refused), (0, 1));
    assert!(has(
        &on_disk(directory.path()),
        marker("text", 0).as_bytes()
    ));
    assert_eq!(previews(&store).len(), 11);
    assert!(store.get(&entries[0].opaque_id, None).is_err());
    store.insert("text/plain", b"and it goes on").unwrap();
    drop(reader);
    store.remove_many(&entries[1..2]).unwrap();
    let erasures = settled(&store);
    assert_eq!((erasures.finished, erasures.refused), (1, 1));
    let disk = on_disk(directory.path());
    assert!((0..2).all(|n| !has(&disk, marker("text", n).as_bytes())));
    store.shutdown().unwrap();
}

/// Two stores do the same made-up work, one of them without the erasing: every answer is
/// the same, only the files differ. So this also compares every entry after an erasing with
/// one that no erasing has touched.
#[test]
fn without_the_erasing_nothing_differs_but_the_bytes_that_stay() {
    let directories = [(); 2].map(|()| tempfile::tempdir().unwrap());
    let stores: [_; 2] = std::array::from_fn(|n| open_leaving(directories[n].path(), n == 1));
    let mut state = 5_u64;
    let mut random = move |below: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((state >> 33) % below) as usize
    };
    for step in 0..150 {
        let (what, which, size) = (random(6), random(1000), SIZES[random(6)]);
        let text = marker("text", step).repeat(size / 20 + 1);
        let answers = stores.each_ref().map(|store| {
            let entries = whole(store);
            // What the ids are is up to chance, so an entry is named by its place.
            let any = entries.get(which % entries.len().max(1));
            let answer = match (what, any) {
                (0, Some((it, _))) => store.remove_many(&[target(it)]).map(|()| None),
                (1, Some((it, _))) => store
                    .replace(&it.id, it.revision, "text/plain", text.as_bytes())
                    .map(Some),
                (2, Some((it, _))) => {
                    let done = store.favorite(&it.id, it.revision, !it.favorite);
                    done.map(|()| None)
                }
                _ => store.insert("text/plain", text.as_bytes()).map(Some),
            };
            if step % 30 == 29 {
                settled(store);
            }
            let answer = answer.map(|it| it.map(|it| (it.revision, it.preview)));
            let entries: Vec<_> = whole(store)
                .into_iter()
                .map(|(it, bytes)| {
                    let state = (it.revision, it.kind, it.favorite, it.current, it.byte_size);
                    (state, it.preview, bytes)
                })
                .collect();
            let answer = answer.map_err(|error| error.to_string());
            (answer, store.revision().unwrap(), entries)
        });
        assert!(answers[0] == answers[1], "step {step}");
    }
    let left: Vec<HashSet<usize>> = (0..2)
        .map(|n| {
            let erasures = settled(&stores[n]);
            assert_eq!(erasures.refused, 0);
            assert_eq!(erasures.finished > 0, n == 0);
            let entries = whole(&stores[n]);
            stores[n].shutdown().unwrap();
            let living = markers(&entries.into_iter().flat_map(|it| it.1).collect::<Vec<_>>());
            let mut left = markers(&on_disk(directories[n].path()));
            left.retain(|n| !living.contains(n));
            left
        })
        .collect();
    assert!(left[0].is_empty(), "{:?}", left[0]);
    assert!(!left[1].is_empty());
    // Turned on again, it erases what was left before.
    drop(stores);
    let store = open(directories[1].path());
    assert_eq!(settled(&store).finished, 1);
    let left_now = markers(&on_disk(directories[1].path()));
    assert!(left[1].is_disjoint(&left_now));
    store.shutdown().unwrap();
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
            let bytes = store.get(&it.id, Some(it.revision)).unwrap().bytes;
            (it, bytes)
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
    if history.join("history.db-ready").exists() {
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
/// The even ones are deleted. A kill while they are erased leaves them deleted and all others
/// whole, and the rest is erased later.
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
            // Which erases the rest at once, without the pause for further deletions.
            store.shutdown().unwrap();
            let expected: HashSet<_> = (0..COUNT).filter(|n| all || !gone(*n)).collect();
            assert_eq!(left, expected.len(), "{mode}");
            assert_eq!(markers(&on_disk(&history)), expected, "{mode}");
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
            // Which erases at once.
            store.shutdown().unwrap();
        }
        _ => panic!("unknown mode {mode}"),
    }
    // Under another name first, so that nobody finds it empty.
    fs::write(root.join("doing"), start.elapsed().as_micros().to_string()).unwrap();
    fs::rename(root.join("doing"), root.join("done")).unwrap();
    thread::sleep(TIMEOUT);
}
