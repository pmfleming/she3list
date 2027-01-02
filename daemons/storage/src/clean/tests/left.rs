// What a removal that was stopped has taken out: what of it goes later, and what does not.
use super::*;
use rustix::fs::{AtFlags, Mode, RenameFlags, linkat, mkdirat, renameat_with};
use std::io::Write as _;

const THEIRS: &str = "theirs";
// How many files with their text there are in the cache's home, outside of what is on its
// way, and how many among that.
fn theirs(config: &Config) -> (usize, usize) {
    let removals = state::removals(config);
    let text = |path: &&PathBuf| fs::read_to_string(path).is_ok_and(|it| it == THEIRS);
    let all = tree_files(&config.home);
    let (within, outside): (Vec<_>, Vec<_>) = all
        .iter()
        .filter(text)
        .partition(|path| path.starts_with(&removals));
    (outside.len(), within.len())
}
// Something of somebody's that is older than any removal.
fn old_things(config: &Config) -> PathBuf {
    let old = config.home.join("old");
    fs::create_dir_all(old.join("full")).unwrap();
    fs::create_dir_all(old.join("empty")).unwrap();
    for name in ["file", "linked", "full/file"] {
        fs::write(old.join(name), THEIRS).unwrap();
    }
    // So old that no clock takes it for something of now.
    for name in ["file", "linked", "full/file", "full", "empty"] {
        let file = File::open(old.join(name)).unwrap();
        file.set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000))
            .unwrap();
    }
    std::thread::sleep(Duration::from_millis(30));
    old
}

#[test]
fn what_is_moved_later_into_what_was_taken_out_goes_back_however_old_it_is() {
    type Moves = fn(&Path, &File);
    fn rename(from: PathBuf, folder: &File, name: &str) {
        let (here, flags) = (rustix::fs::CWD, RenameFlags::NOREPLACE);
        renameat_with(here, from, folder, name, flags).unwrap();
    }
    let cases: [(&str, Moves); 6] = [
        ("a file", |old, folder| {
            rename(old.join("file"), folder, "new")
        }),
        ("another name of a file", |old, folder| {
            let none = AtFlags::empty();
            linkat(rustix::fs::CWD, old.join("linked"), folder, "new", none).unwrap();
        }),
        ("a folder", |old, folder| {
            rename(old.join("full"), folder, "new")
        }),
        ("an empty folder", |old, folder| {
            rename(old.join("empty"), folder, "new")
        }),
        ("a folder that was just changed", |old, folder| {
            fs::write(old.join("full/more"), "").unwrap();
            fs::remove_file(old.join("full/more")).unwrap();
            rename(old.join("full"), folder, "new");
        }),
        ("a new folder", |_, folder| {
            mkdirat(folder, "new", Mode::RWXU).unwrap()
        }),
    ];
    // In the folder that was taken out, and in one inside it.
    for place in ["pkg", "pkg/lib"] {
        for (case, moves) in cases {
            let (_temp, config, modules) = node_modules();
            let folder = File::open(modules.join(place)).unwrap();
            let old = old_things(&config);
            assert_eq!(interrupt(&config, &modules).removed, 1);
            moves(&old, &folder);
            let before = theirs(&config);
            let run = manual(&config, &idle);
            assert_eq!(
                theirs(&config),
                (before.0 + before.1, 0),
                "{case} in {place}"
            );
            let new = modules.join(place).join("new");
            assert!(new.exists(), "{case} in {place}: {run:?}");
            assert_eq!(on_its_way(&config), 0, "{case} in {place}");
        }
    }
}

// As `chown -R` over a whole home does it, also where nothing changes.
fn owned_once_more(links: &Path, state: &str) {
    for link in tree_files(links) {
        if link.extension().is_some_and(|it| it == state) {
            let (here, uid) = (rustix::fs::CWD, Some(rustix::process::getuid()));
            rustix::fs::chownat(here, link, uid, None, AtFlags::SYMLINK_NOFOLLOW).unwrap();
        }
    }
}

#[test]
fn a_link_that_somebody_has_touched_says_nothing_about_time_any_more() {
    // It says when this was taken out. Then something old is put into it.
    let (_temp, config, modules) = node_modules();
    let folder = File::open(modules.join("pkg")).unwrap();
    let old = old_things(&config);
    interrupt(&config, &modules);
    let (here, flags) = (rustix::fs::CWD, RenameFlags::NOREPLACE);
    renameat_with(here, old.join("file"), &folder, "new", flags).unwrap();
    std::thread::sleep(Duration::from_millis(30));
    owned_once_more(&state::removals(&config), "from");
    let before = theirs(&config);
    let run = manual(&config, &idle);
    assert_eq!(theirs(&config), (before.0 + before.1, 0), "{run:?}");
    assert!(modules.join("pkg/new").exists());
}

#[test]
fn another_folder_in_the_place_where_a_removal_was_stopped_goes_back() {
    let removals = |config: &Config| state::removals(config);
    let (here, flags) = (rustix::fs::CWD, RenameFlags::NOREPLACE);
    let (_temp, config, modules) = node_modules();
    fs::write(modules.join("pkg/lib/e.js"), "e.js").unwrap();
    let folder = File::open(modules.join("pkg")).unwrap();
    let old = old_things(&config);
    let lib = |config: &Config| {
        let files = tree_files(&removals(config));
        files.iter().any(|it| it.ends_with("lib/e.js"))
            && !files.iter().any(|it| it.ends_with("lib/d.js"))
    };
    let at = now() + 31 * DAY;
    let snapshot = measured(&config, at, &idle);
    let stop = |_| lib(&config);
    let stopped = run(&config, &snapshot, Trigger::Shutdown, at, &idle, &stop);
    assert_eq!(stopped.removed, 4, "{stopped:?}");
    renameat_with(&folder, "lib", here, config.home.join("lib"), flags).unwrap();
    renameat_with(here, old.join("full"), &folder, "lib", flags).unwrap();
    std::thread::sleep(Duration::from_millis(30));
    owned_once_more(&removals(&config), "upto");
    let before = theirs(&config);
    let run = manual(&config, &idle);
    assert_eq!(theirs(&config), (before.0 + before.1, 0), "{run:?}");
}

#[test]
fn a_single_file_that_is_written_while_the_removal_stops_goes_back() {
    let (_temp, config, modules) = node_modules();
    let path = modules.join("0.js");
    fs::write(&path, "0.js").unwrap();
    fs::remove_dir_all(modules.join("pkg")).unwrap();
    let mut file = File::options().append(true).open(&path).unwrap();
    let written = file.metadata().unwrap().modified().unwrap();
    let removals = state::removals(&config);
    let compared =
        || (tree_files(&removals).iter()).any(|it| it.extension().is_some_and(|it| it == "gone"));
    let at = now() + 31 * DAY;
    let snapshot = measured(&config, at, &idle);
    let wrote = Cell::new(false);
    let stop = |_| {
        if compared() && !wrote.replace(true) {
            (&file).write_all(THEIRS.as_bytes()).unwrap();
            file.set_modified(written).unwrap();
        }
        wrote.get()
    };
    let stopped = run(&config, &snapshot, Trigger::Shutdown, at, &idle, &stop);
    assert!(stopped.timed_out && wrote.get(), "{stopped:?}");
    // It is back at once, and nothing of this cache was removed.
    assert!(path.exists() && stopped.partial.is_empty(), "{stopped:?}");
    file.flush().unwrap();
    manual(&config, &idle);
    assert!(path.exists(), "it was deleted");
    assert_eq!(fs::read_to_string(&path).unwrap(), "0.jstheirs");
    assert_eq!(on_its_way(&config), 0);
}

// What the one link says of the time when this was taken out, as if that had been another one.
fn taken_out(config: &Config, change: &dyn Fn(&mut Vec<String>)) {
    let links = tree_files(&state::removals(config));
    let link = links
        .iter()
        .find(|it| it.extension().is_some_and(|it| it == "of"));
    let link = link.unwrap();
    let text = fs::read_link(link).unwrap();
    let mut words: Vec<_> = (text.to_str().unwrap().split(' '))
        .map(str::to_owned)
        .collect();
    change(&mut words);
    fs::remove_file(link).unwrap();
    std::os::unix::fs::symlink(words.join(" "), link).unwrap();
}

#[test]
fn what_was_taken_out_before_the_clock_was_set_goes_back() {
    let add = |word: &mut String, by: i64| {
        *word = (word.parse::<i64>().unwrap() + by).to_string();
    };
    type Change<'c> = (&'c str, &'c dyn Fn(&mut Vec<String>), bool);
    let cases: [Change; 5] = [
        ("as it was", &|_| (), false),
        (
            "the clock was set back by a minute since",
            &|it| add(&mut it[3], -60_000),
            true,
        ),
        (
            "the clock was set forward by a minute since",
            &|it| add(&mut it[3], 60_000),
            true,
        ),
        (
            "nobody has it open from before the machine was started",
            &|it| {
                add(&mut it[3], -60_000);
                it[4] = "another".into();
            },
            false,
        ),
        (
            "it says another time than its link has",
            &|it| add(&mut it[1], -1),
            true,
        ),
    ];
    for (case, change, back) in cases {
        let (_temp, config, modules) = node_modules();
        interrupt(&config, &modules);
        taken_out(&config, change);
        let run = manual(&config, &idle);
        assert_eq!(run.removed, if back { 0 } else { 3 }, "{case}: {run:?}");
        assert_eq!(files(&modules), if back { 3 } else { 0 }, "{case}");
        assert_eq!(on_its_way(&config), 0, "{case}");
    }
}

#[test]
fn a_single_file_that_was_compared_when_the_daemon_died_goes_back_at_the_next_start() {
    let (_temp, config, modules) = node_modules();
    interrupt(&config, &modules);
    let removals = fs::read_dir(state::removals(&config)).unwrap();
    let mut entries = removals.flatten().map(|it| it.path());
    let gone = entries.find(|it| it.extension().is_some_and(|it| it == "gone"));
    let gone = gone.unwrap();
    fs::remove_dir_all(&gone).unwrap();
    fs::write(&gone, "a file").unwrap();
    assert!(left_over(&config).is_empty());
    assert_eq!(fs::read_to_string(modules.join("pkg")).unwrap(), "a file");
}

#[test]
fn a_new_folder_made_in_what_is_being_deleted_stays() {
    for place in ["pkg", "pkg/lib"] {
        for step in 1.. {
            let (_temp, config, modules) = node_modules();
            let folder = File::open(modules.join(place)).unwrap();
            let at = now() + 31 * DAY;
            let snapshot = measured(&config, at, &idle);
            let (steps, made) = (Cell::new(0), Cell::new(None));
            let expired = |_| {
                if steps.replace(steps.get() + 1) == step {
                    made.set(Some(mkdirat(&folder, "new", Mode::RWXU).is_ok()));
                }
                false
            };
            let run = run(&config, &snapshot, Trigger::Manual, at, &idle, &expired);
            let Some(made) = made.get() else { break };
            let there = modules.join(place).join("new").is_dir();
            assert_eq!(there, made, "{place}, {step}: {run:?}");
        }
    }
}

#[test]
fn what_has_no_record_of_where_it_was_is_never_deleted() {
    let (_temp, config, modules) = node_modules();
    interrupt(&config, &modules);
    for entry in fs::read_dir(state::removals(&config)).unwrap().flatten() {
        if entry.path().extension().is_some_and(|it| it != "gone") {
            fs::remove_file(entry.path()).unwrap();
        }
    }
    let left = on_its_way(&config);
    assert_eq!(left, 3);
    for _ in 0..2 {
        manual(&config, &idle);
        assert_eq!(on_its_way(&config), left);
    }
    let left = left_over(&config);
    assert_eq!((left.len(), left[0].waits_for), (1, WaitsFor::Place));
    assert_eq!(on_its_way(&config), 3);
    // Where it was is known, and not all of the rest: then it goes back there.
    let (_temp, config, modules) = node_modules();
    interrupt(&config, &modules);
    for entry in fs::read_dir(state::removals(&config)).unwrap().flatten() {
        if entry.path().extension().is_some_and(|it| it == "of") {
            fs::remove_file(entry.path()).unwrap();
        }
    }
    manual(&config, &idle);
    assert_eq!(on_its_way(&config), 3);
    assert!(left_over(&config).is_empty());
    assert_eq!((on_its_way(&config), files(&modules)), (0, 3));
}

// Packages with folders in them, three deep.
fn deep() -> (tempfile::TempDir, Config, PathBuf) {
    let (temp, config, modules) = node_modules();
    for folder in ["lib/x/y", "lib/z", "more/x"] {
        let folder = modules.join("pkg").join(folder);
        fs::create_dir_all(&folder).unwrap();
        for name in ["1.js", "2.js"] {
            fs::write(folder.join(name), name).unwrap();
        }
    }
    (temp, config, modules)
}

#[test]
fn a_removal_that_was_stopped_anywhere_is_finished_whole() {
    stopped_anywhere((1..).map(|step| (step, deep())));
}

// Nothing goes back only because the times of a file system are coarse.
#[test]
fn a_stopped_removal_is_finished_also_where_times_are_whole_seconds() {
    let steps: Vec<_> = (2..50).step_by(3).map(|step| (step, deep())).collect();
    // So that the caches are older than their removal.
    std::thread::sleep(Duration::from_millis(1100));
    crate::clean::vault::WHOLE_SECONDS.set(true);
    let mut finished = 0;
    for it in steps {
        finished += stopped_anywhere([it].into_iter());
    }
    assert!(finished >= 5, "{finished}");
    // What somebody puts there in the same second is still theirs.
    let (_temp, config, modules) = deep();
    std::thread::sleep(Duration::from_millis(1100));
    let folder = File::open(modules.join("pkg")).unwrap();
    assert!(interrupt(&config, &modules).removed > 0);
    mkdirat(&folder, "new", Mode::RWXU).unwrap();
    manual(&config, &idle);
    assert!(modules.join("pkg/new").exists());
}

// How many were stopped after something had been taken out.
fn stopped_anywhere(
    steps: impl Iterator<Item = (usize, (tempfile::TempDir, Config, PathBuf))>,
) -> usize {
    let mut finished = 0;
    for (step, (_temp, config, modules)) in steps {
        let at = now() + 31 * DAY;
        let snapshot = measured(&config, at, &idle);
        let stop_after = |steps: usize| {
            let asked = Cell::new(0);
            move |_: Instant| asked.replace(asked.get() + 1) >= steps
        };
        let (before, expired) = (files(&modules), stop_after(step));
        let first = run(&config, &snapshot, Trigger::Manual, at, &idle, &expired);
        // And stopped again, before it has done anything and a while later.
        let mut removed = first.removed;
        for steps in [2, 4, 5] {
            let expired = stop_after(steps);
            removed += run(&config, &snapshot, Trigger::Manual, at, &idle, &expired).removed;
        }
        if !modules.join("pkg").exists() {
            removed += manual(&config, &idle).removed;
            assert_eq!(removed, before, "{step}");
            assert!(!modules.join("pkg").exists(), "{step}: something went back");
            assert_eq!(fs::read_dir(state::removals(&config)).unwrap().count(), 0);
            finished += usize::from(first.cancelled);
        }
        if !first.cancelled {
            break;
        }
    }
    finished
}

#[test]
fn another_name_of_what_has_gone_goes_back_when_the_removal_was_stopped_between_them() {
    let (_temp, config, modules) = node_modules();
    let (one, other) = (modules.join("pkg/a.js"), modules.join("pkg/lib/z.js"));
    fs::hard_link(&one, &other).unwrap();
    assert_eq!(interrupt(&config, &modules).removed, 1);
    // Nobody knows any more that it was this daemon that has changed it.
    let run = manual(&config, &idle);
    assert_eq!((run.removed, files(&modules)), (3, 1), "{run:?}");
    assert!(other.exists() && left_over(&config).is_empty());
}

#[test]
fn what_somebody_has_changed_goes_back_also_when_the_removal_is_stopped_then() {
    use std::io::Write as _;
    let (_temp, config, modules) = node_modules();
    let open = File::options().write(true).open(modules.join("pkg/a.js"));
    let mut open = open.unwrap();
    let at = now() + 31 * DAY;
    let snapshot = measured(&config, at, &idle);
    // Written before it is looked at for the last time, and stopped at the next file.
    let steps = Cell::new(0);
    let expired = |_| {
        if !modules.join("pkg").exists() {
            steps.set(steps.get() + 1);
            if steps.get() == 1 {
                open_write(&open);
            }
        }
        steps.get() > 2
    };
    fn open_write(mut file: &File) {
        file.set_len(0).unwrap();
        file.write_all(THEIRS.as_bytes()).unwrap();
    }
    let run = run(&config, &snapshot, Trigger::Manual, at, &idle, &expired);
    open.flush().unwrap();
    assert!(run.cancelled, "{run:?}");
    assert_eq!(theirs(&config), (1, 0), "{run:?}");
    assert!(modules.join("pkg/a.js").exists());
}

// A cleanup of this session that a person ends in the middle of it.
fn stopped_session() -> (Scratch, usize) {
    let scratch = Scratch::new();
    let session = scratch.session(SESSION);
    for name in 0..5 {
        fs::write(session.join("tasks").join(name.to_string()), "task").unwrap();
    }
    let snapshot = scratch.measured(now());
    let before = files(&session);
    stop_in(&scratch, &snapshot, &session);
    let left = on_its_way(&scratch.config);
    assert_eq!(left, before - 1);
    (scratch, left)
}
fn stop_in(scratch: &Scratch, snapshot: &Snapshot, session: &Path) {
    let before = on_its_way(&scratch.config) + files(session);
    let expired = |_| !session.exists() && on_its_way(&scratch.config) < before;
    let named = [session.to_owned()];
    let holder = Owner::assumed(&scratch.config);
    let cleanup = Cleanup {
        owners: Owners::Only(&named),
        activity: &idle,
        expired: &expired,
        available: &plenty,
        proc: &scratch.proc,
        ..Cleanup::live(&holder)
    };
    let cancel = AtomicBool::new(false);
    let policy = &scratch.config.policy;
    let run = cleanup.run(policy, snapshot, Trigger::Manual, &cancel, 60, now());
    assert_eq!(run.unwrap().removed, 1);
}
// More sessions, each with two files, by their numbers.
fn more_sessions(scratch: &Scratch, count: usize) -> Vec<PathBuf> {
    let session = |number| {
        let session = scratch.session(&format!("7d731a9d-dcc5-48cd-81ed-{number:012}"));
        fs::create_dir_all(&session).unwrap();
        for name in ["1", "2"] {
            fs::write(session.join(name), name).unwrap();
        }
        session
    };
    (0..count).map(session).collect()
}

#[tokio::test]
async fn more_is_left_than_is_shown_and_all_of_it_can_be_named() {
    use crate::service::Storage;
    const MANY: usize = 70;
    let scratch = Scratch::new();
    let sessions = more_sessions(&scratch, MANY);
    let snapshot = scratch.measured(now());
    for session in &sessions {
        stop_in(&scratch, &snapshot, session);
    }
    assert_eq!(on_its_way(&scratch.config), MANY);
    let snapshot = scratch.measured(now());
    state::save_snapshot(&scratch.config, &snapshot);
    let storage = Storage::with_clock(scratch.config.clone(), now).unwrap();
    assert_eq!(storage.state().leftovers.len(), 64);
    let revision = storage.state().inventory.unwrap();
    let asked = storage_api::params::CleanParams {
        revision,
        owners: Some(sessions),
    };
    assert_eq!(storage.clean(asked), Ok(()));
    tokio::time::timeout(Duration::from_secs(60), storage.idle())
        .await
        .unwrap();
    assert!(storage.state().leftovers.is_empty());
    assert_eq!(on_its_way(&scratch.config), 0);
}

#[test]
fn one_look_at_the_processes_is_enough_before_all_the_sessions_of_a_request() {
    const MANY: usize = 6;
    let scratch = Scratch::new();
    let sessions = more_sessions(&scratch, 2 * MANY);
    let snapshot = scratch.measured(now());
    let (left, whole) = sessions.split_at(MANY);
    for session in left {
        stop_in(&scratch, &snapshot, session);
    }
    let names = |sessions: &[PathBuf]| -> Vec<String> {
        let name = |it: &PathBuf| it.file_name().unwrap().to_str().unwrap().to_owned();
        sessions.iter().map(name).collect()
    };
    let looks = |sessions: &[PathBuf]| {
        let names = names(sessions);
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        caches::LOOKS.set(0);
        let run = scratch.run(&snapshot, Trigger::Manual, &names);
        (run.removed, caches::LOOKS.get())
    };
    // What is left is where nobody new gets at it.
    assert_eq!(looks(left), (MANY, 1));
    // And once more for each, when it has been taken out. That look serves the next one too,
    // unless it is older than a second by then.
    let begun = Instant::now();
    let (removed, looks) = looks(whole);
    let late = usize::try_from(begun.elapsed().as_secs()).unwrap();
    assert_eq!(removed, 2 * MANY);
    assert!((1 + MANY..=1 + MANY + late).contains(&looks), "{looks}");
}

#[test]
fn a_session_that_comes_into_use_during_a_request_stays_in_its_place() {
    use std::os::unix::fs::MetadataExt as _;
    let scratch = Scratch::new();
    let sessions = more_sessions(&scratch, 2);
    let snapshot = scratch.measured(now());
    // A move changes the ctime, also when it goes back.
    let moved = |it: &Path| {
        fs::metadata(it)
            .map(|it| (it.ctime(), it.ctime_nsec()))
            .ok()
    };
    let before: Vec<_> = sessions.iter().map(|it| moved(it)).collect();
    let used: Cell<Option<usize>> = Cell::new(None);
    // While the first one is deleted, which takes a while, somebody begins to use the other.
    let expired = |_| {
        let gone = sessions.iter().position(|it| !it.exists());
        if let (None, Some(gone)) = (used.get(), gone) {
            used.set(Some(1 - gone));
            let process = scratch.proc.join("77");
            fs::create_dir(&process).unwrap();
            let session = sessions[1 - gone].to_str().unwrap();
            fs::write(process.join("cmdline"), format!("tool\0{session}\0")).unwrap();
            std::thread::sleep(Duration::from_millis(1100));
        }
        false
    };
    let holder = Owner::assumed(&scratch.config);
    let cleanup = Cleanup {
        owners: Owners::Only(&sessions),
        activity: &idle,
        expired: &expired,
        available: &plenty,
        proc: &scratch.proc,
        ..Cleanup::live(&holder)
    };
    let (cancel, policy) = (AtomicBool::new(false), &scratch.config.policy);
    let run = cleanup.run(policy, &snapshot, Trigger::Manual, &cancel, 60, now());
    let run = run.unwrap();
    assert_eq!((run.removed, run.skipped), (2, 1), "{run:?}");
    assert!(noted(&run, "In use by an agent session"), "{run:?}");
    let other = used.get().unwrap();
    assert_eq!(moved(&sessions[other]), before[other], "it was moved");
}

// A program begins to use a session after the last look, and makes its folder anew while that is
// away.
#[test]
fn a_session_that_is_made_anew_while_it_is_away_waits_and_comes_back_after_that_one_is_gone() {
    let scratch = Scratch::new();
    let session = scratch.session(SESSION);
    let before = files(&session);
    let snapshot = scratch.measured(now());
    let (process, place) = (scratch.proc.join("77"), session.clone());
    fs::create_dir(&process).unwrap();
    let cmdline = process.join("cmdline");
    let (pipe, mode) = (rustix::fs::FileType::Fifo, Mode::RUSR | Mode::WUSR);
    rustix::fs::mknodat(rustix::fs::CWD, &cmdline, pipe, mode, 0).unwrap();
    // It answers each look itself, and so it knows when the session is away.
    let program = std::thread::spawn(move || {
        loop {
            let mut asked = fs::File::options().write(true).open(&cmdline).unwrap();
            let away = !place.exists();
            let mut says = "tool\0".to_owned();
            if away {
                fs::create_dir(&place).unwrap();
                fs::write(place.join("new"), "new").unwrap();
                fs::remove_file(&cmdline).unwrap();
                says = format!("tool\0{SESSION}\0");
                fs::write(&cmdline, &says).unwrap();
            }
            asked.write_all(says.as_bytes()).unwrap();
            drop(asked);
            if away {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    let run = scratch.run(&snapshot, Trigger::Manual, &[SESSION]);
    program.join().unwrap();
    assert_eq!((run.removed, run.skipped), (0, 1), "{run:?}");
    assert!(noted(&run, "In use by an agent session"), "{run:?}");
    // Both are whole, and the old one says what it waits for.
    let waits = || {
        let left = left_over(&scratch.config);
        let of = |it: &Leftover| (it.waits_for, it.path.clone());
        left.iter().map(of).collect::<Vec<_>>()
    };
    let for_its_place = [(WaitsFor::Place, Some(session.clone()))];
    let there = || {
        let here = session.exists().then(|| files(&session));
        (here.unwrap_or(0), on_its_way(&scratch.config))
    };
    assert_eq!(
        (waits().as_slice(), there()),
        (&for_its_place[..], (1, before))
    );
    // While it is in use, no request touches either.
    let ask = || {
        let snapshot = scratch.measured(now());
        scratch.run(&snapshot, Trigger::Manual, &[SESSION]).removed
    };
    assert_eq!(
        (ask(), waits().as_slice(), there()),
        (0, &for_its_place[..], (1, before))
    );
    fs::remove_dir_all(&process).unwrap();
    // The one that was looked at goes. Nobody has looked at the other one, and it comes back.
    assert_eq!((ask(), there()), (1, (0, before)));
    assert_eq!((waits(), there()), (vec![], (before, 0)));
    assert_eq!((ask(), waits(), there()), (before, vec![], (0, 0)));
}

#[test]
fn what_a_stopped_pressure_run_has_left_goes_though_the_space_came_back() {
    use crate::model::GIB;
    let triggers = [Trigger::Manual, Trigger::Shutdown, Trigger::Housekeeping];
    for trigger in triggers {
        // Used three days ago: no age selects it, and no budget.
        let (_temp, config, modules, at) = cold_projects(1);
        fs::write(modules[0].join("pkg/more.js"), "more").unwrap();
        let snapshot = measured(&config, at, &idle);
        let holder = Owner::assumed(&config);
        let low = |_: &Path| Ok(10 * GIB);
        let stop = |_| !modules[0].join("pkg").exists() && on_its_way(&config) < 2;
        let cleanup = Cleanup {
            activity: &idle,
            available: &low,
            expired: &stop,
            ..Cleanup::live(&holder)
        };
        let cancel = AtomicBool::new(false);
        let run_of = |cleanup: &Cleanup, trigger| {
            let run = cleanup.run(&config.policy, &snapshot, trigger, &cancel, 60, at);
            run.unwrap()
        };
        assert_eq!(run_of(&cleanup, Trigger::Pressure).removed, 1);
        assert_eq!(on_its_way(&config), 1);
        let cleanup = Cleanup {
            available: &plenty,
            expired: &until_deadline,
            ..cleanup
        };
        let run = run_of(&cleanup, trigger);
        assert_eq!((run.removed, on_its_way(&config)), (1, 0), "{trigger:?}");
    }
}

#[test]
fn a_switch_that_is_off_holds_back_what_goes_by_itself_and_nobody_who_asks() {
    let (_temp, config, modules) = node_modules();
    interrupt(&config, &modules);
    let left = on_its_way(&config);
    let off = Config {
        policy: attended_only(&config.policy),
        ..config.clone()
    };
    let snapshot = measured(&off, now(), &idle);
    let go = |trigger| {
        run(&off, &snapshot, trigger, now(), &idle, &|_| false);
        on_its_way(&off)
    };
    let unattended = [Trigger::Shutdown, Trigger::Housekeeping, Trigger::Pressure];
    for trigger in unattended {
        assert_eq!(go(trigger), left, "{trigger:?}");
    }
    assert_eq!(go(Trigger::Manual), 0);
}

#[test]
fn what_is_left_of_an_agent_session_goes_only_when_it_is_named_again() {
    let (scratch, left) = stopped_session();
    let snapshot = scratch.measured(now());
    let waits = left_over(&scratch.config);
    assert_eq!(waits.len(), 1);
    assert_eq!(waits[0].waits_for, WaitsFor::Request);
    assert_eq!(waits[0].owner, Some(scratch.session(SESSION)));
    for trigger in [
        Trigger::Shutdown,
        Trigger::Housekeeping,
        Trigger::Pressure,
        Trigger::Manual,
    ] {
        scratch.run(&snapshot, trigger, &[]);
        assert_eq!(on_its_way(&scratch.config), left, "{trigger:?}");
    }
    // Nor with another one.
    scratch.run(&snapshot, Trigger::Manual, &[OTHER]);
    assert!(!scratch.session(OTHER).exists());
    assert_eq!(on_its_way(&scratch.config), left);
    // Nor while a process has it open where it is now.
    let (process, at) = (scratch.proc.join("456"), &waits[0].at);
    fs::create_dir(&process).unwrap();
    fs::write(process.join("cmdline"), "bash\0").unwrap();
    std::os::unix::fs::symlink(at.join("tasks"), process.join("cwd")).unwrap();
    scratch.run(&snapshot, Trigger::Manual, &[SESSION]);
    assert_eq!(on_its_way(&scratch.config), left);
    fs::remove_dir_all(&process).unwrap();
    scratch.run(&snapshot, Trigger::Manual, &[SESSION]);
    assert_eq!(on_its_way(&scratch.config), 0);
}

#[test]
fn a_pin_holds_what_is_left_of_what_was_there() {
    let (mut scratch, left) = stopped_session();
    let session = scratch.session(SESSION);
    for pin in [
        session.clone(),
        session.join("tasks/1"),
        scratch.root.clone(),
    ] {
        scratch.config.policy.excluded_projects = vec![pin];
        let snapshot = scratch.measured(now());
        scratch.run(&snapshot, Trigger::Manual, &[SESSION]);
        assert_eq!(on_its_way(&scratch.config), left);
        let waits = left_over(&scratch.config);
        assert_eq!(waits[0].waits_for, WaitsFor::Unpinning);
    }
    // The same for a cache, that every trigger may take.
    let (_temp, config, modules) = node_modules();
    interrupt(&config, &modules);
    let left = on_its_way(&config);
    let mut pinned = config.clone();
    // Around it, and another package of the same cache, which is left out whole then.
    fs::create_dir(modules.join("other")).unwrap();
    for pin in [modules.parent().unwrap().into(), modules.join("other")] {
        pinned.policy.excluded_projects = vec![pin];
        let snapshot = measured(&pinned, now(), &idle);
        for trigger in [Trigger::Manual, Trigger::Shutdown] {
            run(&pinned, &snapshot, trigger, now(), &idle, &|_| false);
            assert_eq!(on_its_way(&config), left, "{trigger:?}");
        }
    }
    let snapshot = measured(&config, now(), &idle);
    run(&config, &snapshot, Trigger::Shutdown, now(), &idle, &|_| {
        false
    });
    assert_eq!(on_its_way(&config), 0);
}

#[test]
fn what_is_left_of_one_owner_is_not_finished_for_another() {
    let (_temp, config, modules) = node_modules();
    interrupt(&config, &modules);
    let left = on_its_way(&config);
    let snapshot = measured(&config, now(), &idle);
    let only = |owner: PathBuf| {
        let owners = [owner];
        let holder = Owner::assumed(&config);
        let cleanup = Cleanup {
            owners: Owners::Only(&owners),
            activity: &idle,
            available: &plenty,
            ..Cleanup::live(&holder)
        };
        let cancel = AtomicBool::new(false);
        let trigger = Trigger::Manual;
        let run = cleanup.run(&config.policy, &snapshot, trigger, &cancel, 30, now());
        run.unwrap()
    };
    only(config.home.join("Work"));
    assert_eq!(on_its_way(&config), left);
    only(config.home.join("Projects"));
    assert_eq!(on_its_way(&config), 0);
}
