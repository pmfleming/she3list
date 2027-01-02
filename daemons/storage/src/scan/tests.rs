use super::{AtomicBool, Config, Observation, Policy, QUICK, active, fs, scan};
use crate::model::{Category, Kind};
use storage_api::model::{About, RootsIn};
// A quick scan whose observation walk may visit `entries` per root.
fn scan_limited(config: &Config, entries: usize, probes: super::Probes) -> crate::model::Snapshot {
    let budget = super::Budget { entries, ..QUICK };
    let how = (Observation::Quick(None), budget);
    let cancel = AtomicBool::new(false);
    super::scan_budgeted(config, &config.policy, &cancel, probes, how).unwrap()
}
#[test]
fn a_directory_is_listed_only_as_far_as_the_budget_can_visit() {
    let temporary = tempfile::tempdir().unwrap();
    for i in 0..50 {
        fs::write(temporary.path().join(format!("{i:02}")), "").unwrap();
    }
    let (some, all) = super::listing(temporary.path(), 10).unwrap();
    assert_eq!((some.len(), all), (10, false));
    assert!(some.is_sorted());
    let (every, all) = super::listing(temporary.path(), 50).unwrap();
    assert_eq!((every.len(), all), (50, true));
    assert_eq!(every[0].file_name().unwrap(), "00");
    assert_eq!(
        super::listing(temporary.path(), 0).unwrap(),
        (vec![], false)
    );
}
// There can be as many of these as a walk has entries, and the owner reads of a few.
#[test]
fn of_many_logs_in_the_old_form_only_the_first_are_held() {
    let mut logs = super::InOldForm::default();
    assert_eq!(logs.note(), None);
    for number in 0..10_000 {
        logs.add(format!("/run/{number}").into());
    }
    assert_eq!((logs.first.len(), logs.first.capacity()), (8, 8));
    let note = logs.note().unwrap();
    assert!(note.ends_with(
        ": /run/0, /run/1, /run/2, /run/3, /run/4, /run/5, /run/6, /run/7 and 9992 more"
    ));
}
#[test]
fn overlapping_roots_and_hard_links_are_counted_once_without_remembering_every_inode() {
    use std::os::unix::fs::MetadataExt;
    let temporary = tempfile::tempdir().unwrap();
    let home = temporary.path().canonicalize().unwrap();
    let projects = home.join("Projects");
    let cache = home.join(".cache");
    let download = cache.join("pip/http-v2");
    fs::create_dir_all(&download).unwrap();
    fs::create_dir_all(cache.join("other")).unwrap();
    fs::create_dir_all(&projects).unwrap();
    fs::write(download.join("data"), vec![1u8; 64 * 1024]).unwrap();
    // A hard link outside the candidate, measured later by observation.
    fs::hard_link(download.join("data"), cache.join("other/alias")).unwrap();
    fs::write(projects.join("notes"), vec![1u8; 64 * 1024]).unwrap();
    let c = Config {
        home: home.clone(),
        workspace_roots: vec![projects.clone()],
        // Both overlap what cleanup inventory measures already.
        observation_roots: vec![cache.clone(), projects.clone()],
        agent_scratch: None,
        state_directory: None,
        policy: Policy::default(),
    };
    let result = scan(&c, &c.policy, &AtomicBool::new(false)).unwrap();
    assert_eq!(result.candidates.len(), 1);
    let data = fs::metadata(download.join("data")).unwrap().blocks() * 512;
    assert!(result.candidates[0].bytes >= data);
    let row = |path: &std::path::Path, category: Category| {
        let row = result
            .usage
            .iter()
            .find(|u| u.path == path && u.category == category);
        row.map_or(0, |u| u.bytes)
    };
    assert!(
        row(&cache, Category::ManagedElsewhere) < data,
        "{:?}",
        result.usage
    );
    assert!(row(&projects, Category::Projects) >= data);
    assert_eq!(row(&projects, Category::ManagedElsewhere), 0);
}
#[test]
fn private_observations_and_their_budget_do_not_obscure_cleanup_inventory() {
    use std::os::unix::fs::PermissionsExt;
    let temporary = tempfile::tempdir().unwrap();
    let home = temporary.path().canonicalize().unwrap();
    let projects = home.join("Projects");
    let profile = projects.join("p/target/debug");
    fs::create_dir_all(profile.join("deps")).unwrap();
    fs::write(profile.join(".cargo-lock"), "").unwrap();
    fs::write(profile.join("deps/data"), "artifact").unwrap();
    let observation = home.join("system");
    let private = observation.join("private");
    fs::create_dir_all(&private).unwrap();
    fs::set_permissions(&private, fs::Permissions::from_mode(0o000)).unwrap();
    let c = Config {
        home,
        workspace_roots: vec![projects],
        observation_roots: vec![observation.clone()],
        agent_scratch: None,
        state_directory: None,
        policy: Policy::default(),
    };
    let usage = |snapshot: &crate::model::Snapshot| {
        let row = snapshot.usage.iter().find(|u| u.path == observation);
        row.map(|u| (u.partial, u.unreadable)).unwrap()
    };
    let result = scan(&c, &c.policy, &AtomicBool::new(false)).unwrap();
    assert!(result.complete && result.errors.is_empty());
    assert_eq!(result.candidates.len(), 1);
    if !rustix::process::getuid().is_root() {
        assert_eq!(usage(&result).1, 1);
    }
    let probes = super::Probes {
        activity: &active,
        proc: std::path::Path::new("/proc"),
        at: crate::model::now(),
        atime: &|_| true,
        places: crate::advise::system(),
    };
    let limited = scan_limited(&c, 1, probes);
    assert!(limited.complete && limited.errors.is_empty());
    assert_eq!(limited.candidates.len(), 1);
    assert!(!limited.observation_notes.is_empty());
    assert!(usage(&limited).0);
    fs::set_permissions(&private, fs::Permissions::from_mode(0o700)).unwrap();
}
// Allocated bytes under `roots`, each inode once: what a complete,
// deduplicated inventory of them finds.
fn du(roots: &[&std::path::Path]) -> u64 {
    use std::os::unix::fs::MetadataExt;
    let mut seen = std::collections::HashSet::new();
    let mut todo: Vec<_> = roots.iter().map(|root| root.to_path_buf()).collect();
    let mut total = 0;
    while let Some(path) = todo.pop() {
        let meta = fs::symlink_metadata(&path).unwrap();
        if !seen.insert((meta.dev(), meta.ino())) {
            continue;
        }
        total += meta.blocks() * 512;
        if meta.is_dir() {
            todo.extend(fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
        }
    }
    total
}
fn remainder(snapshot: &crate::model::Snapshot) -> &crate::model::Usage {
    let mut rows = snapshot
        .usage
        .iter()
        .filter(|u| u.category == Category::NotMeasured);
    let row = rows.next().unwrap();
    assert!(rows.next().is_none(), "{:?}", snapshot.usage);
    assert_eq!(row.category, Category::NotMeasured);
    row
}
// Every row but the remainder: all of it is on the fixture's device.
fn rows(snapshot: &crate::model::Snapshot) -> u64 {
    let rows = snapshot
        .usage
        .iter()
        .filter(|u| u.category != Category::NotMeasured);
    rows.map(|u| u.bytes).sum()
}
// A workspace with a Cargo profile whose units are all cold a month from
// now, a file hard-linked between it and an observation root, an agent
// session inside another observation root, and an observation root
// inside another.
struct Accounted {
    _temp: tempfile::TempDir,
    config: Config,
    roots: Vec<std::path::PathBuf>,
}
fn accounted() -> Accounted {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let projects = home.join("Projects");
    let profile = projects.join("p/target/debug");
    let unit = profile.join("build/pkg/0123456789abcdef");
    fs::create_dir_all(unit.join("fingerprint")).unwrap();
    fs::create_dir_all(unit.join("out")).unwrap();
    for lock in [".cargo-lock", ".cargo-build-lock"] {
        fs::write(profile.join(lock), "").unwrap();
    }
    fs::write(unit.join("fingerprint/lib-pkg"), vec![1u8; 9000]).unwrap();
    fs::write(unit.join("out/libpkg.rlib"), vec![1u8; 70_000]).unwrap();
    let cache = home.join("cache");
    fs::create_dir_all(cache.join("inner")).unwrap();
    fs::write(projects.join("notes"), vec![1u8; 64 * 1024]).unwrap();
    fs::hard_link(projects.join("notes"), cache.join("inner/alias")).unwrap();
    let tmp = home.join("tmp");
    let scratch = tmp.join(format!("claude-{}", crate::caches::uid()));
    let session = scratch.join("-p/0b0e7c4e-2f5a-4d1e-9a39-6f1c2d3e4f50");
    fs::create_dir_all(&session).unwrap();
    fs::write(session.join("output"), vec![1u8; 40_000]).unwrap();
    fs::write(tmp.join("other"), vec![1u8; 20_000]).unwrap();
    let config = Config {
        home,
        workspace_roots: vec![projects.clone()],
        observation_roots: vec![cache.clone(), cache.join("inner"), tmp.clone()],
        agent_scratch: Some(scratch.clone()),
        state_directory: None,
        policy: Policy::default(),
    };
    Accounted {
        _temp: temp,
        config,
        roots: vec![projects, scratch, cache, tmp],
    }
}
fn probes(at: u64) -> super::Probes<'static> {
    super::Probes {
        activity: &|_| false,
        proc: std::path::Path::new("/proc"),
        at,
        atime: &|_| true,
        places: crate::advise::system(),
    }
}
const NEXT_MONTH: u64 = 31 * crate::model::DAY;
#[test]
fn what_no_inventory_measured_is_used_less_each_measured_byte_once() {
    let fixture = accounted();
    let at = crate::model::now() + NEXT_MONTH;
    let cancel = AtomicBool::new(false);
    let policy = &fixture.config.policy;
    let quick = Observation::Quick(None);
    let snapshot = super::scan_probed(&fixture.config, policy, &cancel, probes(at), quick);
    let snapshot = snapshot.unwrap();
    let roots: Vec<_> = fixture.roots.iter().map(|p| p.as_path()).collect();
    let measured = du(&roots);
    let row = remainder(&snapshot);
    assert_eq!(snapshot.filesystem.used - row.bytes, measured);
    // The band's bytes are its profile's, the hard link and the session
    // count once, and the nested root adds nothing.
    let band = snapshot
        .candidates
        .iter()
        .find(|c| c.kind == Kind::CargoUnits);
    assert!(band.unwrap().bytes >= 70_000, "{:?}", snapshot.candidates);
    assert_eq!(rows(&snapshot), measured, "{:?}", snapshot.usage);
    let inner = fixture.config.observation_roots[1].clone();
    assert!(snapshot.usage.iter().all(|u| u.path != inner));
    assert!(
        snapshot
            .observation_notes
            .iter()
            .any(|n| n.contains("measured as part of"))
    );
    // The filesystem's mount point names the row.
    assert!(fixture.config.home.starts_with(&row.path));
    assert!(!row.partial);
}
#[test]
fn a_partial_observation_root_leaves_its_shortfall_not_measured() {
    let fixture = accounted();
    let limited = scan_limited(&fixture.config, 1, probes(crate::model::now()));
    let roots: Vec<_> = fixture.roots.iter().map(|p| p.as_path()).collect();
    let row = remainder(&limited);
    assert!(limited.usage.iter().any(|u| u.partial));
    assert_eq!(limited.filesystem.used - row.bytes, rows(&limited));
    assert!(rows(&limited) < du(&roots));
}
#[test]
fn a_store_links_directory_is_not_listed_and_its_files_count_once_through_store_paths() {
    let temporary = tempfile::tempdir().unwrap();
    let home = temporary.path().canonicalize().unwrap();
    let store = home.join("store");
    let links = store.join(".links");
    fs::create_dir_all(&links).unwrap();
    // More entries than the budget below can visit: listing them would
    // leave the root partial.
    for i in 0..40 {
        fs::write(links.join(format!("{i:02}")), vec![1u8; 5000]).unwrap();
    }
    for (path, link) in [
        ("a-pkg/lib", "00"),
        ("b-pkg/lib", "00"),
        ("b-pkg/bin", "01"),
    ] {
        fs::create_dir_all(store.join(path).parent().unwrap()).unwrap();
        fs::hard_link(links.join(link), store.join(path)).unwrap();
    }
    // A `.links` deeper down (Playwright's) is an ordinary directory.
    fs::create_dir_all(store.join("a-pkg/.links")).unwrap();
    fs::write(store.join("a-pkg/.links/own"), vec![1u8; 5000]).unwrap();
    let config = Config {
        home: home.clone(),
        workspace_roots: vec![],
        observation_roots: vec![store.clone()],
        agent_scratch: None,
        state_directory: None,
        policy: Policy::default(),
    };
    let snapshot = scan_limited(&config, 20, probes(crate::model::now()));
    let row = snapshot.usage.iter().find(|u| u.path == store).unwrap();
    assert!(!row.partial, "{:?}", snapshot.observation_notes);
    // Everything but the 38 files linked from nowhere else, and the
    // directory's own blocks.
    let mut expected = du(&[&store]);
    for i in 2..40 {
        let meta = fs::metadata(links.join(format!("{i:02}"))).unwrap();
        expected -= std::os::unix::fs::MetadataExt::blocks(&meta) * 512;
    }
    assert_eq!(row.bytes, expected);
    assert_eq!(rows(&snapshot), expected);
}
#[test]
fn a_thorough_observation_is_reused_by_quick_scans_for_under_a_day() {
    use crate::model::{DAY, Snapshot};
    let fixture = accounted();
    let config = &fixture.config;
    let cancel = AtomicBool::new(false);
    let scan_at = |at: u64, how: Observation| {
        super::scan_probed(config, &config.policy, &cancel, probes(at), how).unwrap()
    };
    let observed = |snapshot: &Snapshot| {
        let observed = snapshot.observed.clone().unwrap();
        (observed.measured_at, observed.thorough)
    };
    let tmp = config.observation_roots[2].clone();
    let row = |snapshot: &Snapshot| {
        let row = snapshot.usage.iter().find(|u| u.path == tmp).unwrap();
        (row.bytes, row.measured_at)
    };
    let at = crate::model::now();
    let thorough = scan_at(at, Observation::Thorough);
    assert_eq!(observed(&thorough), (at, true));
    assert_eq!(thorough.observed.as_ref().unwrap().roots.len(), 2);
    let (bytes, measured_at) = row(&thorough);
    assert_eq!(measured_at, at);
    // Written after the thorough inventory: a quick scan within the day
    // does not see it, and "not measured" holds it.
    let added = tmp.join("added");
    fs::write(&added, vec![1u8; 100_000]).unwrap();
    let added = std::os::unix::fs::MetadataExt::blocks(&fs::metadata(&added).unwrap()) * 512;
    let roots: Vec<_> = fixture.roots.iter().map(|p| p.as_path()).collect();
    let quick = scan_at(at + DAY - 1, Observation::Quick(Some(&thorough)));
    assert_eq!(row(&quick), (bytes, at));
    assert_eq!(observed(&quick), (at, true));
    assert_eq!(rows(&quick), du(&roots) - added);
    assert_eq!(
        quick.filesystem.used - remainder(&quick).bytes,
        rows(&quick)
    );
    // Carried forward by the quick scan, it is reused again until the day
    // is over, then walked again quickly.
    let again = scan_at(at + 3600, Observation::Quick(Some(&quick)));
    assert_eq!(row(&again), (bytes, at));
    let late = scan_at(at + DAY, Observation::Quick(Some(&quick)));
    assert_eq!(row(&late), (bytes + added, at + DAY));
    assert_eq!(observed(&late), (at + DAY, false));
    assert_eq!(rows(&late), du(&roots));
    // A quick observation is never reused, nor one from ahead of the
    // clock, nor one of other roots.
    let after_quick = scan_at(at + DAY + 60, Observation::Quick(Some(&late)));
    assert_eq!(row(&after_quick).1, at + DAY + 60);
    let behind = scan_at(at - 60, Observation::Quick(Some(&thorough)));
    assert_eq!(row(&behind).1, at - 60);
    let mut other = thorough.clone();
    other.observed.as_mut().unwrap().roots.pop();
    let other_roots = scan_at(at + 60, Observation::Quick(Some(&other)));
    assert_eq!(row(&other_roots).1, at + 60);
}
#[test]
fn a_scan_saves_its_advice_with_the_snapshot() {
    let fixture = accounted();
    let base = fixture.config.home.join("nix");
    let auto = base.join("auto");
    fs::create_dir_all(&auto).unwrap();
    let location = fixture.config.workspace_roots[0].join("p/result");
    std::os::unix::fs::symlink(&location, auto.join("root")).unwrap();
    let places = crate::advise::Places {
        auto: &auto,
        tmp: &base,
    };
    let probes = super::Probes {
        places,
        ..probes(crate::model::now())
    };
    let cancel = AtomicBool::new(false);
    let how = Observation::Quick(None);
    let config = &fixture.config;
    let snapshot = super::scan_probed(config, &config.policy, &cancel, probes, how).unwrap();
    // The location is gone: Nix drops such a root at its next collection.
    let advisories = &snapshot.advisories;
    assert_eq!(advisories.len(), 1, "{advisories:?}");
    assert_eq!(
        (advisories[0].about, advisories[0].count),
        (About::NixGcRoots(RootsIn::Dangling), 1)
    );
}
#[test]
fn an_inventory_that_was_cancelled_is_never_complete() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let observed = home.join("system");
    std::fs::create_dir(&observed).unwrap();
    std::fs::write(observed.join("data"), "data").unwrap();
    // Nothing but what is only observed: the last thing that a scan does.
    let config = Config {
        home,
        workspace_roots: vec![],
        observation_roots: vec![observed],
        policy: Policy::default(),
        agent_scratch: None,
        state_directory: None,
    };
    let scan = |cancelled: bool, how: super::Observation| {
        let cancel = AtomicBool::new(cancelled);
        super::scan_probed(&config, &config.policy, &cancel, probes(1000), how).unwrap()
    };
    let whole = scan(false, super::Observation::Thorough);
    assert!(whole.complete, "{:?}", whole.errors);
    for how in [
        super::Observation::Thorough,
        super::Observation::Quick(None),
        super::Observation::Quick(Some(&whole)),
    ] {
        let stopped = scan(true, how);
        assert!(!stopped.complete);
        assert_eq!(stopped.errors, ["Inventory stopped before its end"]);
    }
}
