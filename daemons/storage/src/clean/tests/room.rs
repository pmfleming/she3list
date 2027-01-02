// Cleanups where there is no room: that is when a person asks for one.
use super::guards::{mount, where_mounts_are_private};
use super::*;
use std::os::unix::fs::PermissionsExt as _;

// A cache on a small disk of its own that has the state too, and everything else.
fn small_disk(options: &str) -> (tempfile::TempDir, Config, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    mount(&["-t", "tmpfs", "-o", options, "none"], &home);
    // So long that its name does not fit beside the other things that are known of a link.
    let project = home.join("Projects").join("p".repeat(150));
    let modules = cache_in(&project);
    (temp, config(&home), modules)
}
fn cache_in(project: &Path) -> PathBuf {
    let modules = project.join("node_modules");
    fs::create_dir_all(modules.join("pkg/lib")).unwrap();
    for name in ["package.json", "package-lock.json"] {
        fs::write(project.join(name), "{}").unwrap();
    }
    for name in ["a.js", "b.js", "lib/d.js"] {
        fs::write(modules.join("pkg").join(name), name).unwrap();
    }
    modules
}
// Until not one more byte goes on it, or not one more file.
fn fill(folder: &Path, files: bool) {
    use std::io::Write as _;
    let mut file = File::create(folder.join("full")).unwrap();
    if !files {
        while file.write(&[1; 4096]).is_ok_and(|it| it > 0) {}
        return;
    }
    for number in 0.. {
        if File::create(folder.join(format!("full-{number}"))).is_err() {
            return;
        }
        assert!(number < 10_000, "it does not get full");
    }
}

#[test]
fn what_is_kept_for_a_full_disk_is_there_again_after_the_cleanup() {
    let name = "room::what_is_kept_for_a_full_disk_is_there_again_after_the_cleanup";
    if !where_mounts_are_private(name) {
        return;
    }
    let (_temp, config, _) = small_disk("size=2m");
    let other = cache_in(&config.home.join("Projects").join("q".repeat(150)));
    let kept = || {
        let reserve = state::directory(&config).join("reserve");
        fs::read_dir(reserve).map_or(0, Iterator::count)
    };
    let at = now() + 31 * DAY;
    let go = || {
        let snapshot = measured(&config, at, &idle);
        run(&config, &snapshot, Trigger::Manual, at, &idle, &|_| false)
    };
    left_over(&config);
    assert_eq!(kept(), 8);
    fill(&config.home, false);
    let run = go();
    assert_eq!((run.removed, run.skipped, kept()), (6, 0, 8), "{run:?}");
    assert!(!other.join("pkg").exists());
    // There is nothing kept and no room for it: nothing goes, and it says why.
    let modules = cache_in(&config.home.join("Projects").join("r".repeat(150)));
    fs::remove_dir_all(state::directory(&config).join("reserve")).unwrap();
    fill(&config.home, false);
    let run = go();
    assert_eq!((run.removed, run.skipped, kept()), (0, 1, 0), "{run:?}");
    assert!(
        noted(&run, "What it is cannot be written down: No space left"),
        "{run:?}"
    );
    assert_eq!((files(&modules), on_its_way(&config)), (3, 0));
    // As soon as there is some, both are as before.
    fs::remove_file(config.home.join("full")).unwrap();
    let run = go();
    assert_eq!((run.removed, run.skipped, kept()), (3, 0, 8), "{run:?}");
}

#[test]
fn a_full_disk_beside_that_of_the_state_is_cleaned_as_far_as_it_has_a_place() {
    let name = "room::a_full_disk_beside_that_of_the_state_is_cleaned_as_far_as_it_has_a_place";
    if !where_mounts_are_private(name) {
        return;
    }
    let at = now() + 31 * DAY;
    // Only the state is on a full disk, only the cache, and the cache on one without a file.
    for (state_is_full, cache, removed) in [
        (true, "size=2m", 3),
        (false, "size=2m", 0),
        (false, "size=2m,nr_inodes=40", 0),
    ] {
        let (_temp, config, _) = small_disk("size=2m");
        fs::remove_dir_all(config.home.join("Projects")).unwrap();
        fs::create_dir(config.home.join("Projects")).unwrap();
        mount(
            &["-t", "tmpfs", "-o", cache, "none"],
            &config.home.join("Projects"),
        );
        let modules = cache_in(&config.home.join("Projects").join("p".repeat(150)));
        left_over(&config);
        let snapshot = measured(&config, at, &idle);
        match state_is_full {
            true => fill(&config.home, false),
            false => fill(&config.home.join("Projects"), cache.contains("nr_inodes")),
        }
        let run = run(&config, &snapshot, Trigger::Manual, at, &idle, &|_| false);
        let case = format!("{state_is_full}, {cache}: {run:?}");
        assert_eq!(
            (run.removed, files(&modules)),
            (removed, 3 - removed),
            "{case}"
        );
        assert_eq!(on_its_way(&config), 0, "{case}");
        assert!(removed > 0 || noted(&run, "No space left"), "{case}");
        // And nothing of ours stays there.
        let beside = fs::read_dir(modules.parent().unwrap()).unwrap().flatten();
        assert_eq!(
            beside
                .filter(|it| crate::clean::elsewhere(&it.file_name()))
                .count(),
            0
        );
        assert_eq!(
            fs::read_dir(state::removals(&config)).unwrap().count(),
            0,
            "{case}"
        );
    }
}

#[test]
fn a_full_disk_is_cleaned_all_the_same() {
    if !where_mounts_are_private("room::a_full_disk_is_cleaned_all_the_same") {
        return;
    }
    // Without a byte left, and without a file left.
    for (options, files_only) in [("size=2m", false), ("size=64m,nr_inodes=200", true)] {
        for trigger in [Trigger::Manual, Trigger::Shutdown] {
            let (_temp, config, modules) = small_disk(options);
            let at = now() + 31 * DAY;
            // As the daemon does at its start, while there is room.
            left_over(&config);
            let snapshot = measured(&config, at, &idle);
            fill(&config.home, files_only);
            let run = run(&config, &snapshot, trigger, at, &idle, &|_| false);
            assert_eq!((run.removed, run.skipped), (3, 0), "{options}: {run:?}");
            assert_eq!((files(&modules), on_its_way(&config)), (0, 0));
        }
    }
}

// What may be in the place of the reserve: a link to a folder of somebody's, a folder that
// others may enter, and a file of somebody's among ours. Gives back where the files are that
// have to stay.
fn not_the_reserve(config: &Config, case: &str, size: usize) -> PathBuf {
    let reserve = state::directory(config).join("reserve");
    let theirs = config.home.join("theirs");
    let fill = |folder: &Path, names: std::ops::Range<usize>| {
        for name in names {
            fs::write(folder.join(name.to_string()), vec![b'x'; size]).unwrap();
        }
    };
    left_over(config);
    if case != NOT_OURS[2] {
        fs::remove_dir_all(&reserve).unwrap();
    }
    match case {
        "a link" => {
            fs::create_dir(&theirs).unwrap();
            fs::set_permissions(&theirs, fs::Permissions::from_mode(0o700)).unwrap();
            fill(&theirs, 0..8);
            std::os::unix::fs::symlink(&theirs, &reserve).unwrap();
            theirs
        }
        "open to others" => {
            fs::create_dir(&reserve).unwrap();
            fs::set_permissions(&reserve, fs::Permissions::from_mode(0o755)).unwrap();
            fill(&reserve, 0..8);
            reserve
        }
        _ => {
            fs::remove_file(reserve.join("3")).unwrap();
            fill(&reserve, 3..4);
            reserve
        }
    }
}
const NOT_OURS: [&str; 3] = ["a link", "open to others", "a file of somebody's"];
// One of ours is as large as the first.
const SIZES: [usize; 2] = [8192, 5];
fn theirs(folder: &Path) -> usize {
    let all = tree_files(folder).into_iter();
    all.filter(|it| fs::read(it).unwrap().starts_with(b"xxxxx"))
        .count()
}

#[test]
fn what_is_in_the_place_of_the_reserve_and_is_not_ours_stays() {
    let cases = SIZES.map(|size| NOT_OURS.map(|case| (case, size)));
    for (case, size) in cases.into_iter().flatten() {
        let (_temp, config, _) = node_modules();
        let folder = not_the_reserve(&config, case, size);
        let before = (theirs(&folder), fs::read_dir(&folder).unwrap().count());
        left_over(&config);
        manual(&config, &idle);
        let after = (theirs(&folder), fs::read_dir(&folder).unwrap().count());
        assert_eq!(after, before, "{case}");
        assert!(before.0 > 0);
    }
}

#[test]
fn a_full_disk_takes_nothing_of_what_is_in_the_place_of_the_reserve() {
    let name = "room::a_full_disk_takes_nothing_of_what_is_in_the_place_of_the_reserve";
    if !where_mounts_are_private(name) {
        return;
    }
    for case in NOT_OURS {
        let (_temp, config, modules) = small_disk("size=2m");
        let folder = not_the_reserve(&config, case, SIZES[0]);
        let before = (theirs(&folder), fs::read_dir(&folder).unwrap().count());
        let at = now() + 31 * DAY;
        let snapshot = measured(&config, at, &idle);
        fill(&config.home, false);
        let run = run(&config, &snapshot, Trigger::Manual, at, &idle, &|_| false);
        let after = (theirs(&folder), fs::read_dir(&folder).unwrap().count());
        assert_eq!(after, before, "{case}");
        assert_eq!((run.removed, run.skipped), (0, 1), "{case}: {run:?}");
        assert!(noted(&run, "No space left"), "{case}: {run:?}");
        assert_eq!((files(&modules), on_its_way(&config)), (3, 0), "{case}");
        // A little room is enough, whatever is in that place.
        fs::remove_file(config.home.join("full")).unwrap();
        let run =
            crate::clean::tests::run(&config, &snapshot, Trigger::Manual, at, &idle, &|_| false);
        assert_eq!((run.removed, files(&modules)), (3, 0), "{case}: {run:?}");
        let after = (theirs(&folder), fs::read_dir(&folder).unwrap().count());
        assert_eq!(after, before, "{case}");
    }
}

// The start does not fail for want of room. With what is kept it tries all that it has to try,
// and without that the removal finds out for itself.
#[test]
fn the_look_at_the_start_needs_no_room_on_a_full_disk() {
    if !where_mounts_are_private("room::the_look_at_the_start_needs_no_room_on_a_full_disk") {
        return;
    }
    // A short link needs no block of its own here, but each needs a file.
    let (_temp, config, modules) = small_disk("size=64m,nr_inodes=200");
    let at = now() + 31 * DAY;
    let kept =
        || fs::read_dir(state::directory(&config).join("reserve")).map_or(0, Iterator::count);
    let able = || crate::clean::able(&Owner::assumed(&config)).map_err(|it| format!("{it:#}"));
    left_over(&config);
    let snapshot = measured(&config, at, &idle);
    fill(&config.home, true);
    assert_eq!((able(), kept()), (Ok(()), 0));
    fill_more(&config.home);
    assert_eq!((able(), kept()), (Ok(()), 0));
    assert_eq!(fs::read_dir(state::removals(&config)).unwrap().count(), 0);
    let run = run(&config, &snapshot, Trigger::Manual, at, &idle, &|_| false);
    assert_eq!((run.removed, run.skipped), (0, 1), "{run:?}");
    assert_eq!((files(&modules), on_its_way(&config)), (3, 0));
}

// What has become free since.
fn fill_more(folder: &Path) {
    let more = folder.join("more");
    fs::create_dir(&more).unwrap();
    fill(&more, true);
}
fn next_month() -> u64 {
    now() + 31 * DAY
}
async fn settled(storage: &crate::service::Storage) -> storage_api::model::State {
    let idle = storage.idle();
    tokio::time::timeout(Duration::from_secs(60), idle)
        .await
        .unwrap();
    storage.state()
}

#[tokio::test]
async fn pressure_begins_on_a_disk_without_a_block_and_not_on_one_without_a_file() {
    use crate::service::Storage;
    let name = "room::pressure_begins_on_a_disk_without_a_block_and_not_on_one_without_a_file";
    if !where_mounts_are_private(name) {
        return;
    }
    for (options, files_only, begins) in [
        ("size=2m", false, true),
        ("size=64m,nr_inodes=200", true, false),
    ] {
        let (_temp, config, modules) = small_disk(options);
        let automatic = Policy {
            auto_enabled: true,
            min_free_gib: 1,
            target_free_gib: 1,
            ..Policy::default()
        };
        let storage = Storage::with_clock(config.clone(), next_month).unwrap();
        storage.set_policy(automatic).unwrap();
        storage.scan().unwrap();
        assert_eq!(settled(&storage).await.error, None);
        fill(&config.home, files_only);
        // What is due first is a thorough inventory, and then the cleanup.
        for _ in 0..2 {
            storage.look(true);
            settled(&storage).await;
        }
        let history = storage.history();
        println!("{options}: {history:?}");
        assert_eq!(!history.is_empty(), begins, "{options}");
        assert_eq!(files(&modules), if begins { 0 } else { 3 }, "{options}");
        assert!(history.iter().all(|it| it.trigger == Trigger::Pressure));
    }
}

#[test]
fn the_state_says_why_no_room_is_kept() {
    use crate::service::Storage;
    for case in NOT_OURS {
        let (_temp, config, _) = node_modules();
        let folder = not_the_reserve(&config, case, SIZES[1]);
        let storage = Storage::with_clock(config.clone(), now).unwrap();
        let why = storage.state().no_reserve.unwrap();
        assert!(why.contains("/reserve"), "{case}: {why}");
        assert!(theirs(&folder) > 0);
    }
    let (_temp, config, _) = node_modules();
    let notes = state::directory(&config).join("reserve/notes");
    let storage = Storage::with_clock(config, now).unwrap();
    let why = || storage.state().no_reserve;
    assert_eq!(why(), None);
    // Also what has come and gone since the last piece of work.
    fs::write(&notes, "mine").unwrap();
    let said = why().unwrap();
    assert!(said.contains("reserve/notes is not the daemon's"), "{said}");
    fs::remove_file(&notes).unwrap();
    assert_eq!(why(), None);
}
