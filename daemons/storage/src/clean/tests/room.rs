// Cleanups where there is no room: that is when a person asks for one.
use super::guards::{mount, where_mounts_are_private};
use super::*;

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
