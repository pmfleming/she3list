// What a cleanup must leave alone although it was measured, planned or begun.
use super::*;

// A cleanup during which something happens once, right before the next file goes
// when `when` is true.
fn meanwhile(config: &Config, when: &dyn Fn() -> bool, happens: &dyn Fn()) -> Run {
    let at = now() + 31 * DAY;
    let snapshot = measured(config, at, &idle);
    let happened = Cell::new(false);
    let expired = |_| {
        if !happened.get() && when() {
            happened.set(true);
            happens();
        }
        false
    };
    run(config, &snapshot, Trigger::Manual, at, &idle, &expired)
}

#[test]
fn what_is_moved_out_of_a_cache_during_its_removal_is_left_alone() {
    // The folder of the files themselves, the cache, and the project around it.
    for moved in ["node_modules/pkg", "node_modules", ""] {
        let (_temp, config, modules) = node_modules();
        let project = modules.parent().unwrap();
        let (from, to) = (project.join(moved), config.home.join("moved"));
        let run = meanwhile(&config, &|| files(&modules) == 3, &|| {
            fs::rename(&from, &to).unwrap()
        });
        assert_eq!(run.removed, 1, "{moved}: {run:?}");
        let manifests = if moved.is_empty() { 2 } else { 0 };
        assert_eq!(files(&to), 3 + manifests, "{moved}");
        assert!(noted(&run, "partially removed, then"), "{run:?}");
        // Nobody goes on with it later, wherever it is then.
        assert!(state::interrupted(&config).unwrap().is_empty(), "{moved}");
    }
}

#[test]
fn a_folder_in_the_place_of_a_measured_one_keeps_what_is_in_it() {
    let (_temp, config, modules) = node_modules();
    let package = modules.join("pkg");
    let replace = || {
        fs::rename(&package, config.home.join("moved")).unwrap();
        fs::create_dir_all(package.join("lib")).unwrap();
        fs::hard_link(config.home.join("moved/b.js"), package.join("b.js")).unwrap();
        fs::write(package.join("lib/d.js"), "mine").unwrap();
    };
    let run = meanwhile(&config, &|| files(&modules) == 3, &replace);
    assert_eq!(run.removed, 1, "{run:?}");
    assert_eq!(files(&package), 2);
    assert_eq!(files(&config.home.join("moved")), 3);
}

// A cleanup that is stopped after its first file, and what happens before it
// has seen that.
fn stopped(config: &Config, modules: &Path, happens: &dyn Fn()) -> Run {
    let calls = Cell::new(0);
    let expired = |_| {
        if files(modules) < 4 && calls.replace(calls.get() + 1) == 0 {
            happens();
        }
        calls.get() > 0
    };
    let at = now() + 31 * DAY;
    let snapshot = measured(config, at, &idle);
    run(config, &snapshot, Trigger::Shutdown, at, &idle, &expired)
}

#[test]
fn what_is_written_before_a_stop_is_seen_is_not_taken_by_the_next_cleanup() {
    type Happens = fn(&Path);
    let cases: [(&str, Happens, usize); 6] = [
        (
            "a new file",
            |modules| fs::write(modules.join("pkg/mine.js"), "mine").unwrap(),
            4,
        ),
        (
            "a new file in a new folder",
            |modules| {
                fs::create_dir(modules.join("mine")).unwrap();
                fs::write(modules.join("mine/mine.js"), "mine").unwrap();
            },
            4,
        ),
        (
            "another text in a file that was measured",
            |modules| fs::write(modules.join("pkg/c.js"), "mine").unwrap(),
            3,
        ),
        (
            "a file that takes the place of one that was measured",
            |modules| {
                fs::write(modules.join("mine"), "c.js").unwrap();
                fs::rename(modules.join("mine"), modules.join("pkg/c.js")).unwrap();
            },
            3,
        ),
        (
            "a file that was measured, somewhere else",
            |modules| fs::rename(modules.join("pkg/c.js"), modules.join("pkg/mine.js")).unwrap(),
            3,
        ),
        (
            "an empty folder",
            |modules| fs::create_dir(modules.join("mine")).unwrap(),
            3,
        ),
    ];
    for (case, happens, left) in cases {
        let (_temp, config, modules) = node_modules();
        let run = stopped(&config, &modules, &|| happens(&modules));
        assert_eq!((run.removed, files(&modules)), (1, left), "{case}");
        // The time of the stop says nothing about any of it.
        std::thread::sleep(Duration::from_millis(5));
        let run = manual(&config, &idle);
        assert_eq!((run.removed, files(&modules)), (0, left), "{case}: {run:?}");
        assert!(run.resumed.is_empty(), "{case}");
        // It waits for an inventory, as any other cache does.
        assert!(state::interrupted(&config).unwrap().is_empty(), "{case}");
    }
}

#[test]
fn a_stopped_removal_goes_on_although_it_has_changed_what_is_left_by_itself() {
    // Two names of one file: the first one's removal changes the other.
    let (_temp, config, modules) = node_modules();
    fs::hard_link(modules.join("pkg/a.js"), modules.join("pkg/lib/z.js")).unwrap();
    let at = now() + 31 * DAY;
    let snapshot = measured(&config, at, &idle);
    let expired = |_| files(&modules) < 5;
    let run = run(&config, &snapshot, Trigger::Shutdown, at, &idle, &expired);
    assert_eq!((run.removed, files(&modules)), (1, 4));
    let run = manual(&config, &idle);
    assert_eq!(run.resumed, vec![modules.clone()], "{run:?}");
    assert_eq!(files(&modules), 0);
}
