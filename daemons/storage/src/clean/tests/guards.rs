// What a cleanup must leave alone although it was measured, planned or begun.
use super::*;
use std::io::Write as _;

// What somebody does to a cache while it is removed. It says how many files of theirs there
// are afterwards, with their own text in them.
type Happens = fn(&Path, &Open) -> usize;
// What a program that has used the cache before still has open.
struct Open {
    file: File,
    folder: File,
}
const MINE: &str = "mine";
fn theirs(written: std::io::Result<()>) -> usize {
    usize::from(written.is_ok())
}
fn with_their_text(home: &Path) -> usize {
    let text = |path: &&PathBuf| fs::read_to_string(path).is_ok_and(|text| text == MINE);
    tree_files(home).iter().filter(text).count()
}

#[test]
fn nothing_that_somebody_else_does_during_a_removal_is_lost_at_any_step_of_it() {
    let cases: [(&str, Happens); 8] = [
        ("a new file", |modules, _| {
            theirs(fs::write(modules.join("pkg/new.js"), MINE))
        }),
        ("a new file in a new folder", |modules, _| {
            fs::create_dir_all(modules.join("pkg/new")).unwrap();
            theirs(fs::write(modules.join("pkg/new/new.js"), MINE))
        }),
        ("another text in the place of a file", |modules, _| {
            fs::write(modules.join("new"), MINE).unwrap();
            let _ = fs::rename(modules.join("new"), modules.join("pkg/b.js"));
            1
        }),
        ("another package in the place of this one", |modules, _| {
            let _ = fs::rename(modules.join("pkg"), modules.with_file_name("moved"));
            fs::create_dir_all(modules.join("pkg/lib")).unwrap();
            theirs(fs::write(modules.join("pkg/lib/d.js"), MINE))
        }),
        ("another cache in the place of this one", |modules, _| {
            fs::rename(modules, modules.with_file_name("moved")).unwrap();
            fs::create_dir_all(modules.join("pkg")).unwrap();
            theirs(fs::write(modules.join("pkg/a.js"), MINE))
        }),
        ("a link in the place of the cache", |modules, _| {
            let moved = modules.with_file_name("moved");
            fs::rename(modules, &moved).unwrap();
            fs::create_dir_all(moved.join("pkg")).unwrap();
            fs::write(moved.join("pkg/b.js"), MINE).unwrap();
            std::os::unix::fs::symlink(&moved, modules).unwrap();
            1
        }),
        // A file that has no name any more was deleted before it was written.
        ("a text written to a file that was open", |_, open| {
            use std::os::unix::fs::MetadataExt as _;
            (&open.file).write_all(MINE.as_bytes()).unwrap();
            usize::from(open.file.metadata().unwrap().nlink() > 0)
        }),
        ("a new file in a folder that was open", |_, open| {
            use rustix::fs::{Mode, OFlags, openat};
            let flags = OFlags::CREATE | OFlags::WRONLY;
            let made = openat(&open.folder, "new.js", flags, Mode::RUSR | Mode::WUSR);
            theirs(
                made.map(File::from)
                    .map_err(Into::into)
                    .and_then(|mut it| it.write_all(MINE.as_bytes())),
            )
        }),
    ];
    for (case, happens) in cases {
        for step in 0.. {
            let (_temp, config, modules) = node_modules();
            let open = Open {
                file: File::options()
                    .write(true)
                    .open(modules.join("pkg/c.js"))
                    .unwrap(),
                folder: File::open(modules.join("pkg")).unwrap(),
            };
            let at = now() + 31 * DAY;
            let snapshot = measured(&config, at, &idle);
            let (steps, theirs) = (Cell::new(0), Cell::new(None));
            let expired = |_| {
                if steps.replace(steps.get() + 1) == step {
                    theirs.set(Some(happens(&modules, &open)));
                }
                false
            };
            let run = run(&config, &snapshot, Trigger::Manual, at, &idle, &expired);
            let Some(theirs) = theirs.get() else {
                // Every step was tried: the package and its four files were asked about.
                assert!(step >= 7, "{case}: {step}");
                break;
            };
            let home = &config.home;
            assert_eq!(with_their_text(home), theirs, "{case}, {step}: {run:?}");
            // And it is where it belongs, not with what is on its way.
            let removals = state::removals(&config);
            assert_eq!(with_their_text(&removals), 0, "{case}, {step}: {run:?}");
        }
    }
}

#[test]
fn what_is_moved_out_of_a_cache_before_it_goes_is_left_alone() {
    // The package, the cache, and the project around it, at the last look before the move.
    for moved in ["node_modules/pkg", "node_modules", ""] {
        let (_temp, config, modules) = node_modules();
        let project = modules.parent().unwrap();
        let (from, to) = (project.join(moved), config.home.join("moved"));
        let at = now() + 31 * DAY;
        let snapshot = measured(&config, at, &idle);
        let steps = Cell::new(0);
        let expired = |_| {
            if steps.replace(steps.get() + 1) == 1 {
                fs::rename(&from, &to).unwrap();
            }
            false
        };
        let run = run(&config, &snapshot, Trigger::Manual, at, &idle, &expired);
        assert_eq!((run.removed, run.skipped), (0, 1), "{moved}: {run:?}");
        let manifests = if moved.is_empty() { 2 } else { 0 };
        assert_eq!(files(&to), 4 + manifests, "{moved}");
        assert_eq!(on_its_way(&config), 0, "{moved}");
    }
}

// Runs a test of this file again where it may mount something. It is this user's own
// little world: nobody else sees what is mounted there. True inside of it.
pub(super) fn where_mounts_are_private(test: &str) -> bool {
    const INSIDE: &str = "STORAGE_TEST_MOUNTS";
    if std::env::var_os(INSIDE).is_some() {
        return true;
    }
    let world = || {
        let mut command = std::process::Command::new("unshare");
        command.args(["--user", "--map-root-user", "--mount"]);
        command
    };
    let allowed = world()
        .args(["mount", "--bind", "/proc", "/proc"])
        .output()
        .is_ok_and(|it| it.status.success());
    if !allowed {
        println!("SKIPPED {test}: nothing can be mounted here, as in the sandbox of Nix");
        return false;
    }
    let name = format!("clean::tests::{test}");
    let output = world()
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", &name, "--nocapture"])
        .env(INSIDE, "yes")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && said.contains("1 passed"),
        "{said}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    false
}
pub(super) fn mount(what: &[&str], at: &Path) {
    let mut command = std::process::Command::new("mount");
    let output = command.args(what).arg(at).output().unwrap();
    assert!(output.status.success(), "{output:?}");
}
// Something of somebody else's on the same file system.
fn treasure(config: &Config) -> PathBuf {
    let treasure = config.home.join("treasure");
    fs::create_dir_all(treasure.join("lib")).unwrap();
    for name in ["a.js", "b.js", "lib/d.js"] {
        fs::write(treasure.join(name), MINE).unwrap();
    }
    treasure
}

#[test]
fn what_is_mounted_in_a_cache_is_not_the_cache() {
    if !where_mounts_are_private("guards::what_is_mounted_in_a_cache_is_not_the_cache") {
        return;
    }
    let at = now() + 31 * DAY;
    // A folder and a file, each of them there before it is measured, and after that.
    for (place, source) in [("pkg/lib", ""), ("pkg/b.js", "b.js")] {
        for before in [true, false] {
            let (_temp, config, modules) = node_modules();
            let source = treasure(&config).join(source);
            let here = || {
                let source = source.to_str().unwrap();
                mount(&["--bind", source], &modules.join(place));
            };
            if before {
                here();
            }
            let snapshot = measured(&config, at, &idle);
            if !before {
                here();
            }
            let run = run_all(&config, &snapshot, at);
            assert_eq!(run.removed, 0, "{place}, {before}: {run:?}");
            assert_eq!(with_their_text(&config.home.join("treasure")), 3);
            assert!(modules.join("pkg/a.js").exists(), "{place}, {before}");
            assert_eq!(on_its_way(&config), 0);
        }
    }
    // At every step of the removal, where its package was and where it is by then.
    for step in 0.. {
        let (_temp, config, modules) = node_modules();
        let source = treasure(&config);
        let snapshot = measured(&config, at, &idle);
        let (steps, removals) = (Cell::new(0), state::removals(&config));
        let expired = |_| {
            if steps.replace(steps.get() + 1) == step {
                let moved = fs::read_dir(&removals).unwrap().flatten();
                let moved = moved.map(|it| it.path().join("lib"));
                let place = moved
                    .chain([modules.join("pkg/lib")])
                    .find(|it| it.is_dir());
                if let Some(place) = place {
                    mount(&["--bind", source.to_str().unwrap()], &place);
                }
            }
            false
        };
        run(&config, &snapshot, Trigger::Manual, at, &idle, &expired);
        assert_eq!(with_their_text(&source), 3, "{step}");
        if steps.get() <= step {
            break;
        }
    }
}
fn run_all(config: &Config, snapshot: &Snapshot, at: u64) -> Run {
    run(
        config,
        snapshot,
        Trigger::Manual,
        at,
        &idle,
        &until_deadline,
    )
}

#[test]
fn a_cache_on_another_mount_goes_by_way_of_a_folder_beside_it() {
    if !where_mounts_are_private(
        "guards::a_cache_on_another_mount_goes_by_way_of_a_folder_beside_it",
    ) {
        return;
    }
    let at = now() + 31 * DAY;
    let (_temp, config, _) = node_modules();
    let projects = config.workspace_roots[0].clone();
    mount(&["-t", "tmpfs", "none"], &projects);
    let modules = projects.join("web/node_modules");
    fs::create_dir_all(modules.join("pkg")).unwrap();
    for name in [
        "../package.json",
        "../package-lock.json",
        "pkg/a.js",
        "pkg/b.js",
    ] {
        fs::write(modules.join(name), name).unwrap();
    }
    let run = interrupt(&config, &modules);
    assert_eq!((run.removed, files(&modules)), (1, 0), "{run:?}");
    // It is beside the cache, and the state knows where. No inventory counts it as anybody's.
    let beside = || {
        let names = fs::read_dir(modules.parent().unwrap()).unwrap().flatten();
        let ours = names.filter(|it| super::super::elsewhere(&it.file_name()));
        ours.map(|it| it.path()).collect::<Vec<_>>()
    };
    let left = left_over(&config);
    assert_eq!((left.len(), beside().len()), (1, 1));
    assert!(left[0].at.starts_with(&beside()[0]));
    assert_eq!(left[0].waits_for, WaitsFor::Cleanup);
    assert!(measured(&config, at, &idle).candidates.is_empty());
    // The next cleanup deletes it, and the folder with it.
    let run = manual(&config, &idle);
    assert_eq!((run.removed, beside().len()), (1, 0), "{run:?}");
    assert_eq!(fs::read_dir(state::removals(&config)).unwrap().count(), 0);
}

#[test]
fn a_pin_keeps_what_it_leads_to_however_it_is_written() {
    use std::os::unix::fs::symlink;
    let at = now() + 31 * DAY;
    let keep = |pin: PathBuf, config: &Config| Config {
        policy: Policy {
            excluded_projects: vec![pin],
            ..config.policy.clone()
        },
        ..config.clone()
    };
    for inside in [
        "Projects",
        "Projects/web",
        "Projects/web/node_modules/pkg/lib",
    ] {
        let (_temp, config, modules) = node_modules();
        let link = config.home.join("link");
        symlink(config.home.join(inside), &link).unwrap();
        let snapshot = measured(&config, at, &idle);
        assert!(snapshot.candidates[0].eligible);
        let run = run_all(&keep(link, &config), &snapshot, at);
        // The plan knows it too, and does not even select it.
        assert_eq!((run.removed, run.skipped), (0, 0), "{inside}: {run:?}");
        assert_eq!(files(&modules), 4, "{inside}");
    }
}

#[test]
fn a_cache_that_holds_something_pinned_is_left_out_whole() {
    let pinned = |config: &Config, path: &Path| Config {
        policy: Policy {
            excluded_projects: vec![path.into()],
            auto_enabled: true,
            ..config.policy.clone()
        },
        ..config.clone()
    };
    let at = now() + 31 * DAY;
    let low = |_: &Path| Ok(crate::model::GIB);
    for legacy in [true, false] {
        let (_temp, config, profile) = build_script_profile(legacy);
        let inside = profile.join(if legacy { "deps" } else { "incremental" });
        let before = tree_files(&profile);
        // Selected before the pin was there, and looked at with it.
        let shown = measured(&config, at, &idle);
        assert!(shown.candidates.iter().any(|c| c.eligible));
        let config = pinned(&config, &inside);
        let planned = measured(&config, at, &idle);
        let whole = planned.candidates.iter().find(|c| c.path == profile);
        let whole = whole.unwrap();
        assert!(!whole.eligible && whole.reason == Reason::Pinned);
        for snapshot in [&shown, &planned] {
            for trigger in [Trigger::Manual, Trigger::Shutdown, Trigger::Pressure] {
                let holder = Owner::assumed(&config);
                let cleanup = Cleanup {
                    activity: &idle,
                    available: &low,
                    ..Cleanup::live(&holder)
                };
                let cancel = AtomicBool::new(false);
                let run = cleanup.run(&config.policy, snapshot, trigger, &cancel, 30, at);
                assert_eq!(run.unwrap().removed, 0, "{trigger:?}");
            }
        }
        assert_eq!(tree_files(&profile), before);
    }
    // The same for an agent session that a request names.
    let mut scratch = Scratch::new();
    let notes = scratch.session(SESSION).join("scratchpad/notes.md");
    scratch.config.policy.excluded_projects = vec![notes.clone()];
    let snapshot = scratch.measured(now());
    let run = scratch.run(&snapshot, Trigger::Manual, &[SESSION]);
    assert_eq!((run.removed, run.skipped), (0, 1), "{run:?}");
    assert!(notes.exists());
}

#[test]
fn a_file_that_is_mounted_in_a_cache_keeps_all_of_it() {
    if !where_mounts_are_private("guards::a_file_that_is_mounted_in_a_cache_keeps_all_of_it") {
        return;
    }
    let at = now() + 31 * DAY;
    // What is mounted is another file of the same disk, and the same file once more.
    for other in [true, false] {
        for before in [true, false] {
            let (_temp, config, modules) = node_modules();
            fs::create_dir(modules.join("before")).unwrap();
            fs::write(modules.join("before/e.js"), "e.js").unwrap();
            let place = modules.join("pkg/b.js");
            let source = match other {
                true => treasure(&config).join("b.js"),
                false => place.clone(),
            };
            let here = || mount(&["--bind", source.to_str().unwrap()], &place);
            if before {
                here();
            }
            let snapshot = measured(&config, at, &idle);
            let eligible = snapshot.candidates.iter().any(|c| c.eligible);
            assert_eq!(eligible, !before, "{other}: {snapshot:?}");
            if !before {
                here();
            }
            let steps = Cell::new(0);
            let moved = Cell::new(false);
            let expired = |_| {
                steps.set(steps.get() + 1);
                moved.set(moved.get() || on_its_way(&config) > 0);
                false
            };
            let run = run(&config, &snapshot, Trigger::Manual, at, &idle, &expired);
            assert_eq!(run.removed, 0, "{other}, {before}: {run:?}");
            assert_eq!(files(&modules), 5, "{other}, {before}");
            assert!(!moved.get());
        }
    }
}

#[test]
fn what_is_on_a_disk_that_is_away_for_a_while_is_known_when_it_comes_back() {
    let test = "guards::what_is_on_a_disk_that_is_away_for_a_while_is_known_when_it_comes_back";
    if !where_mounts_are_private(test) {
        return;
    }
    let (_temp, config, modules) = node_modules();
    // The projects are on another mount, which has all of them.
    let (projects, disk) = (config.workspace_roots[0].clone(), config.home.join("disk"));
    fs::rename(&projects, &disk).unwrap();
    fs::create_dir(&projects).unwrap();
    let come = || mount(&["--bind", disk.to_str().unwrap()], &projects);
    let go = || {
        let gone = std::process::Command::new("umount").arg(&projects).output();
        assert!(gone.unwrap().status.success());
    };
    come();
    assert_eq!(interrupt(&config, &modules).removed, 1);
    let settle = || left_over(&config);
    assert_eq!(settle().len(), 1);
    let known = |path: &Path| path.join("web").exists();
    // At the place where the disk was there is an empty folder, or not even that.
    for without in [false, true] {
        go();
        assert!(!known(&projects));
        if without {
            fs::remove_dir(&projects).unwrap();
        }
        let away = settle();
        assert_eq!(away.len(), 1, "it is forgotten");
        assert_eq!(away[0].waits_for, WaitsFor::Disk);
        manual(&config, &idle);
        if without {
            fs::create_dir(&projects).unwrap();
        }
        come();
        assert_eq!(settle()[0].waits_for, WaitsFor::Cleanup);
    }
    let run = manual(&config, &idle);
    assert_eq!(run.removed, 3, "{run:?}");
    assert!(settle().is_empty());
    assert_eq!(fs::read_dir(state::removals(&config)).unwrap().count(), 0);
    // A folder that is really gone, where its disk is, is forgotten.
    fs::create_dir(modules.join("pkg")).unwrap();
    fs::write(modules.join("pkg/a.js"), "a.js").unwrap();
    fs::write(modules.join("pkg/b.js"), "b.js").unwrap();
    assert_eq!(interrupt(&config, &modules).removed, 1);
    let beside = settle()[0].at.parent().unwrap().to_owned();
    fs::remove_dir_all(beside).unwrap();
    assert!(settle().is_empty());
    assert_eq!(fs::read_dir(state::removals(&config)).unwrap().count(), 0);
}
