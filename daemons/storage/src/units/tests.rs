use super::{Membership, UnitScan};
use crate::{
    caches,
    clean::{Cleanup, Owners},
    model::{
        Candidate, Category, Config, DAY, GIB, Held, Kind, Policy, Reason, Run, Snapshot, Trigger,
        now, plan, replan,
    },
    scan::{self, Observation, Probes},
    service::Storage,
    state::{Kept, made as state},
    tree,
};
use std::{
    fs::{self, FileTimes},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, Instant, UNIX_EPOCH},
};
// A Cargo profile written just now, judged a month later: last use can
// only be made newer than its ctime, through atime, so a warm unit is one
// read "yesterday" by that clock.
pub(super) struct Profile {
    _temp: tempfile::TempDir,
    pub(super) config: Config,
    pub(super) path: PathBuf,
    pub(super) at: u64,
}
const COLD: [&str; 3] = [
    "build/pkg/0000000000000001",
    "build/app/0000000000000002",
    "build/pkg/0000000000000005",
];
impl Profile {
    // Cargo 1.100's layout: cold compile units (one an empty out/ only,
    // one whose binary is hard-linked at the root), a build-script run
    // unit, a warm unit, things in build/ that are no unit, and two
    // incremental directories, one warm.
    pub(super) fn modern() -> Self {
        let profile = Self::new(&[".cargo-build-lock", ".cargo-lock", ".cargo-artifact-lock"]);
        for file in [
            "build/pkg/0000000000000001/fingerprint/lib-pkg",
            "build/pkg/0000000000000001/out/libpkg.rlib",
            "build/app/0000000000000002/fingerprint/bin-app",
            "build/app/0000000000000002/out/app-0b",
            "build/pkg/0000000000000003/fingerprint/run-build-script-build-script-build",
            "build/pkg/0000000000000003/out/gen.rs",
            "build/pkg/0000000000000003/run/output",
            "build/pkg/0000000000000004/fingerprint/lib-pkg",
            "build/pkg/0000000000000004/out/libpkg.rlib",
            "build/pkg/not-a-unit/file",
            "build/stray",
            "incremental/app-1abc/s-h0-x1/query-cache.bin",
            "incremental/app-1abc/s-h0-x1.lock",
            "incremental/lib-2def/s-h1-y2/dep-graph.bin",
            "incremental/stray",
        ] {
            profile.write(file);
        }
        fs::create_dir_all(profile.path.join("build/pkg/0000000000000005/out")).unwrap();
        let binary = profile.path.join("build/app/0000000000000002/out/app-0b");
        fs::hard_link(binary, profile.path.join("app")).unwrap();
        for warm in [
            "build/pkg/0000000000000004/out/libpkg.rlib",
            "incremental/lib-2def/s-h1-y2/dep-graph.bin",
        ] {
            profile.read_at(warm, profile.at - 2 * DAY);
        }
        profile
    }
    // Cargo before 1.100: no build lock, units are not <pkg>/<16 hex>.
    pub(super) fn legacy() -> Self {
        let profile = Self::new(&[".cargo-lock"]);
        for file in [
            "deps/libpkg-0a.rlib",
            ".fingerprint/pkg-0a/lib-pkg",
            "build/pkg-0a/0000000000000001/fingerprint/lib-pkg",
            "incremental/app-1abc/s-h0-x1/query-cache.bin",
        ] {
            profile.write(file);
        }
        profile
    }
    fn new(locks: &[&str]) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let path = home.join("Projects/p/target/debug");
        fs::create_dir_all(&path).unwrap();
        for lock in locks {
            fs::write(path.join(lock), "").unwrap();
        }
        let config = Config {
            home: home.clone(),
            workspace_roots: vec![home.join("Projects")],
            observation_roots: vec![],
            agent_scratch: None,
            state_directory: None,
            policy: Policy::default(),
        };
        Self {
            _temp: temp,
            config,
            path,
            at: now() + 31 * DAY,
        }
    }
    pub(super) fn write(&self, file: &str) {
        let path = self.path.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, vec![b'x'; 5000]).unwrap();
    }
    // A read of `file` at `at`, as relatime would record it.
    pub(super) fn read_at(&self, file: &str, at: u64) {
        let time = UNIX_EPOCH + Duration::from_secs(at);
        let file = fs::File::options().write(true).open(self.path.join(file));
        let times = FileTimes::new().set_accessed(time);
        file.unwrap().set_times(times).unwrap();
    }
    pub(super) fn scan(&self, policy: &Policy, at: u64, atime: bool) -> Snapshot {
        let probes = Probes {
            activity: &|_| false,
            proc: Path::new("/proc"),
            at,
            atime: &move |_| atime,
            places: crate::advise::system(),
        };
        let cancel = AtomicBool::new(false);
        let mut snapshot = scan::scan_probed(
            &self.config,
            policy,
            &cancel,
            probes,
            Observation::Quick(None),
        )
        .unwrap();
        // Planned with plenty of space, whatever this disk has.
        plan(&mut snapshot, policy, at, Trigger::Manual, u64::MAX);
        snapshot
    }
    pub(super) fn band<'s>(&self, snapshot: &'s Snapshot, kind: Kind) -> Option<&'s Candidate> {
        snapshot.candidates.iter().find(|c| c.kind == kind)
    }
}
// Blocks freed by removing a tree: directories, and files without other
// links.
fn freed(path: &Path) -> u64 {
    let meta = fs::symlink_metadata(path).unwrap();
    let own = if meta.is_dir() || meta.nlink() == 1 {
        meta.blocks() * 512
    } else {
        0
    };
    let children = fs::read_dir(path).into_iter().flatten().flatten();
    own + children.map(|entry| freed(&entry.path())).sum::<u64>()
}
fn listed(membership: &Membership, band: &Path) -> Vec<String> {
    let units = membership.bands[band].iter();
    units.map(|u| u.path.display().to_string()).collect()
}

#[test]
fn a_scan_shows_each_profiles_cold_units_as_two_bands() {
    let profile = Profile::modern();
    let snapshot = profile.scan(&Policy::default(), profile.at, true);
    let parent = snapshot
        .candidates
        .iter()
        .find(|c| c.kind == Kind::Cargo)
        .unwrap();
    let units = profile.band(&snapshot, Kind::CargoUnits).unwrap();
    let incremental = profile.band(&snapshot, Kind::CargoIncremental).unwrap();
    assert_eq!(units.path, profile.path.join("build"));
    assert_eq!(incremental.path, profile.path.join("incremental"));
    for band in [units, incremental] {
        // Grouped under the profile's owner; off, so never selected.
        assert_eq!(band.project, parent.project);
        assert!(!band.eligible && !band.protected, "{band:?}");
        assert_eq!(band.reason, Reason::UnitsOff);
        assert!(band.newest <= profile.at - 7 * DAY);
    }
    assert_eq!((units.units, incremental.units), (Some(3), Some(1)));
    // Bytes really freed: the binary's other link at the root keeps
    // its blocks, so they are not counted.
    let cold: u64 = COLD
        .iter()
        .map(|unit| freed(&profile.path.join(unit)))
        .sum();
    assert_eq!(units.bytes, cold);
    let binary = fs::metadata(profile.path.join("app")).unwrap().blocks() * 512;
    assert!(binary > 0 && parent.bytes >= cold + binary);
    let session = freed(&profile.path.join("incremental/app-1abc"));
    assert_eq!(incremental.bytes, session);
    // The bands' bytes are the profile's own: usage counts every block
    // once (the binary's two links once), as without bands.
    let measured = snapshot
        .usage
        .iter()
        .filter(|u| u.category != Category::NotMeasured);
    let usage: u64 = measured.map(|u| u.bytes).sum();
    let projects = profile.config.workspace_roots[0].clone();
    assert_eq!(usage, freed(&projects) + binary, "{:?}", snapshot.usage);
}

#[test]
fn a_scans_unit_membership_is_exact_and_kept_beside_the_snapshot() {
    let profile = Profile::modern();
    let snapshot = profile.scan(&Policy::default(), profile.at, true);
    let units = profile.band(&snapshot, Kind::CargoUnits).unwrap();
    let incremental = profile.band(&snapshot, Kind::CargoIncremental).unwrap();
    // Membership: oldest first, never a run unit, a warm unit or
    // anything that is not <pkg>/<16 hex>; each fingerprint is the one a
    // fresh walk of the unit alone finds.
    let membership = snapshot.membership.clone().unwrap();
    let scan = snapshot.unit_scan.clone().unwrap();
    assert_eq!(membership.revision, scan.revision);
    assert_eq!(membership.revision, snapshot.revision);
    assert_eq!(membership.scanned_at, profile.at);
    let mut members = listed(&membership, &units.path);
    members.sort();
    assert_eq!(
        members,
        [
            "app/0000000000000002",
            "pkg/0000000000000001",
            "pkg/0000000000000005"
        ]
    );
    assert_eq!(listed(&membership, &incremental.path), ["app-1abc"]);
    let (cancel, deadline) = (
        AtomicBool::new(false),
        Instant::now() + Duration::from_secs(600),
    );
    for unit in &membership.bands[&units.path] {
        let path = units.path.join(&unit.path);
        let fresh = tree::tree(&path, Kind::Cargo, &cancel, deadline).unwrap();
        assert_eq!(fresh.summary.fingerprint, unit.fingerprint, "{unit:?}");
        assert_eq!(freed(&path), unit.bytes, "{unit:?}");
    }
    // Saved privately beside the snapshot, never with it.
    state::save_snapshot(&profile.config, &snapshot);
    let saved = state::file(&profile.config, Kept::Units);
    let private: Membership = state::load(&profile.config, Kept::Units).unwrap();
    assert_eq!(private.bands.len(), 2);
    let shown = fs::read_to_string(state::file(&profile.config, Kept::Snapshot));
    let shown = shown.unwrap();
    assert!(!shown.contains("0000000000000001") && !shown.contains("membership"));
    let parent = snapshot
        .candidates
        .iter()
        .find(|c| c.kind == Kind::Cargo)
        .unwrap();
    assert_eq!(parent.units, None);
    // A scan without cold units removes the stale membership.
    let fresh = profile.scan(&Policy::default(), now(), true);
    assert!(profile.band(&fresh, Kind::CargoUnits).is_none());
    state::save_snapshot(&profile.config, &fresh);
    assert!(!saved.exists());
}

#[test]
fn a_legacy_profile_has_an_incremental_band_only() {
    let profile = Profile::legacy();
    let snapshot = profile.scan(&Policy::default(), profile.at, true);
    assert!(snapshot.candidates.iter().any(|c| c.kind == Kind::Cargo));
    assert!(
        profile.band(&snapshot, Kind::CargoUnits).is_none(),
        "{snapshot:?}"
    );
    let incremental = profile.band(&snapshot, Kind::CargoIncremental).unwrap();
    assert_eq!(incremental.units, Some(1));
}

#[test]
fn no_band_is_measured_where_reads_are_not_recorded_or_units_are_recent() {
    let profile = Profile::modern();
    let snapshot = profile.scan(&Policy::default(), profile.at, false);
    assert!(snapshot.candidates.iter().all(|c| !super::band(c.kind)));
    assert!(snapshot.membership.unwrap().bands.is_empty());
    assert!(
        snapshot
            .observation_notes
            .iter()
            .any(|n| n.contains("noatime")),
        "{:?}",
        snapshot.observation_notes
    );
    // Units are cold after unit retention, and never inside the warm
    // window: with a warm window of 40 days nothing is cold yet.
    let policy = Policy {
        warm_hours: 40 * 24,
        ..Policy::default()
    };
    let snapshot = profile.scan(&policy, profile.at, true);
    assert!(snapshot.candidates.iter().all(|c| !super::band(c.kind)));
    let policy = Policy {
        unit_retention_days: 40,
        ..Policy::default()
    };
    let snapshot = profile.scan(&policy, profile.at, true);
    assert!(snapshot.candidates.iter().all(|c| !super::band(c.kind)));
}

// A cleanup of `snapshot` as the service or tend runs it, with plenty of
// free space and no tools running.
fn clean(profile: &Profile, snapshot: &Snapshot, policy: &Policy, trigger: Trigger) -> Run {
    clean_at(profile, snapshot, policy, trigger, profile.at, Owners::All)
}
fn clean_at(
    profile: &Profile,
    snapshot: &Snapshot,
    policy: &Policy,
    trigger: Trigger,
    at: u64,
    owners: Owners,
) -> Run {
    let holder = state::Owner::assumed(&profile.config);
    let cleanup = Cleanup {
        owners,
        activity: &|_| false,
        available: &|_| Ok(u64::MAX),
        ..Cleanup::live(&holder)
    };
    let cancel = AtomicBool::new(false);
    let run = cleanup.run(policy, snapshot, trigger, &cancel, 60, at);
    run.unwrap()
}
fn armed() -> Policy {
    Policy {
        units_enabled: true,
        shutdown_enabled: true,
        auto_enabled: true,
        ..Policy::default()
    }
}
// Scanned and saved as an inventory is, with its membership.
fn inventory(profile: &Profile, policy: &Policy) -> Snapshot {
    let snapshot = profile.scan(policy, profile.at, true);
    state::save_snapshot(&profile.config, &snapshot);
    snapshot
}
// The units of its build folder in the order in which they go: by their last use in whole
// seconds, and so by the moment at which this test has written them too.
fn in_order(profile: &Profile, snapshot: &Snapshot) -> Vec<PathBuf> {
    let band = profile.path.join("build");
    let units = &snapshot.membership.as_ref().unwrap().bands[&band];
    units.iter().map(|unit| band.join(&unit.path)).collect()
}
fn noted(run: &Run, text: &str) -> bool {
    run.details.iter().any(|d| d.contains(text))
}
// Blocks of files with no other link: what unlinking them reclaims.
fn reclaimable(path: &Path) -> u64 {
    let meta = fs::symlink_metadata(path).unwrap();
    if !meta.is_dir() {
        return if meta.nlink() == 1 {
            meta.blocks() * 512
        } else {
            0
        };
    }
    let children = fs::read_dir(path).unwrap().flatten();
    children.map(|entry| reclaimable(&entry.path())).sum()
}
const SURVIVORS: [&str; 12] = [
    ".cargo-build-lock",
    ".cargo-lock",
    ".cargo-artifact-lock",
    "build/pkg/0000000000000003/fingerprint/run-build-script-build-script-build",
    "build/pkg/0000000000000003/out/gen.rs",
    "build/pkg/0000000000000003/run/output",
    "build/pkg/0000000000000004/fingerprint/lib-pkg",
    "build/pkg/0000000000000004/out/libpkg.rlib",
    "build/pkg/not-a-unit/file",
    "build/stray",
    "incremental/lib-2def/s-h1-y2/dep-graph.bin",
    "incremental/stray",
];

#[test]
fn cold_units_are_removed_while_warm_run_and_other_entries_and_linked_artifacts_survive() {
    let profile = Profile::modern();
    let policy = armed();
    let snapshot = inventory(&profile, &policy);
    let parent = snapshot.candidates.iter().find(|c| c.kind == Kind::Cargo);
    assert!(!parent.unwrap().eligible);
    for kind in [Kind::CargoUnits, Kind::CargoIncremental] {
        let band = profile.band(&snapshot, kind).unwrap();
        assert!(band.eligible, "{band:?}");
        assert_eq!(band.reason, Reason::UnitsCold);
    }
    // Another owner's request leaves the bands alone.
    let elsewhere = [profile.config.home.join("Projects/other")];
    let other = Owners::Only(&elsewhere);
    let run = clean_at(
        &profile,
        &snapshot,
        &policy,
        Trigger::Manual,
        profile.at,
        other,
    );
    assert_eq!(run.removed, 0);
    let expected: u64 = COLD
        .iter()
        .map(|u| reclaimable(&profile.path.join(u)))
        .sum();
    let expected = expected + reclaimable(&profile.path.join("incremental/app-1abc"));
    let owner = [snapshot.candidates[0].project.clone()];
    let only = Owners::Only(&owner);
    let run = clean_at(
        &profile,
        &snapshot,
        &policy,
        Trigger::Manual,
        profile.at,
        only,
    );
    assert_eq!(run.skipped, 0, "{:?}", run.details);
    assert_eq!(run.removed, 6, "{:?}", run.details);
    // The binary's other link keeps its blocks: unlinked, not counted.
    assert_eq!(run.reclaimed, expected);
    for unit in COLD.iter().chain(&["incremental/app-1abc", "build/app"]) {
        assert!(!profile.path.join(unit).exists(), "{unit}");
    }
    for survivor in SURVIVORS {
        assert!(profile.path.join(survivor).is_file(), "{survivor}");
    }
    let binary = profile.path.join("app");
    assert_eq!(fs::read(&binary).unwrap(), vec![b'x'; 5000]);
    assert_eq!(fs::metadata(&binary).unwrap().nlink(), 1);
    assert!(profile.path.join("build/pkg").is_dir());
    // Nothing is on its way any more, and the next scan finds no cold unit left.
    let removals = state::removals(&profile.config);
    assert_eq!(fs::read_dir(removals).unwrap().count(), 0);
    let again = profile.scan(&policy, profile.at, true);
    assert!(again.candidates.iter().all(|c| !super::band(c.kind)));
    assert!(caches::recognized(&profile.config, &again.candidates[0]));
}

#[test]
fn a_unit_changed_or_used_since_the_scan_is_skipped_and_the_rest_removed() {
    let profile = Profile::modern();
    let policy = armed();
    let snapshot = inventory(&profile, &policy);
    profile.write("build/pkg/0000000000000001/out/new.rlib");
    profile.read_at("build/app/0000000000000002/fingerprint/bin-app", profile.at);
    let run = clean(&profile, &snapshot, &policy, Trigger::Housekeeping);
    assert!(
        noted(&run, "removed 1 of 3 units, skipped 2"),
        "{:?}",
        run.details
    );
    assert!(noted(&run, "changed since scan") && run.skipped == 1);
    assert!(profile.path.join(COLD[0]).join("out/new.rlib").exists());
    assert!(
        profile
            .path
            .join(COLD[1])
            .join("fingerprint/bin-app")
            .exists()
    );
    assert!(!profile.path.join(COLD[2]).exists());
    assert!(!profile.path.join("incremental/app-1abc").exists());
}

#[test]
fn a_band_is_refused_whole_on_a_backward_clock_or_without_its_membership() {
    let profile = Profile::modern();
    let policy = armed();
    let snapshot = inventory(&profile, &policy);
    let untouched = |run: &Run, why: &str| {
        assert_eq!(
            (run.removed, run.skipped),
            (0, 2),
            "{why}: {:?}",
            run.details
        );
        assert!(noted(run, why), "{why}: {:?}", run.details);
        for unit in COLD {
            assert!(profile.path.join(unit).exists(), "{why}");
        }
    };
    let earlier = profile.at - 1;
    let run = clean_at(
        &profile,
        &snapshot,
        &policy,
        Trigger::Shutdown,
        earlier,
        Owners::All,
    );
    untouched(&run, "Clock is behind the scan");
    // Read back from disk, a snapshot carries no membership of its own.
    let mut snapshot = snapshot;
    snapshot.membership = None;
    // Another scan's membership is not this snapshot's.
    let measured = profile.scan(&policy, profile.at, true);
    state::save_snapshot(&profile.config, &measured);
    let run = clean(&profile, &snapshot, &policy, Trigger::Shutdown);
    untouched(&run, "Unit membership unavailable");
    let other = Snapshot {
        membership: None,
        ..measured.clone()
    };
    let membership = state::file(&profile.config, Kept::Units);
    fs::write(&membership, "{").unwrap();
    let run = clean(&profile, &other, &policy, Trigger::Shutdown);
    untouched(&run, "Unit membership unavailable");
    assert!(!membership.exists(), "set aside");
    // Missing altogether.
    state::save_snapshot(&profile.config, &other);
    assert!(!membership.exists());
    let run = clean(&profile, &other, &policy, Trigger::Shutdown);
    untouched(&run, "Unit membership unavailable");
    // An inventory just measured carries its own: no file is needed.
    let run = clean(&profile, &measured, &policy, Trigger::Shutdown);
    assert_eq!((run.removed, run.skipped), (6, 0), "{:?}", run.details);
}

#[test]
fn a_shared_cargo_lock_holder_on_the_profile_blocks_its_bands() {
    use rustix::fs::{FlockOperation, flock};
    let profile = Profile::modern();
    let policy = armed();
    let lock = fs::File::open(profile.path.join(".cargo-lock")).unwrap();
    flock(&lock, FlockOperation::NonBlockingLockShared).unwrap();
    // Held at the scan: the profile holds its bands back.
    let snapshot = inventory(&profile, &policy);
    let band = profile.band(&snapshot, Kind::CargoUnits).unwrap();
    assert!(!band.eligible);
    assert_eq!(band.reason, Reason::ProfileHeld(Held::Building));
    assert_eq!(
        clean(&profile, &snapshot, &policy, Trigger::Manual).removed,
        0
    );
    // An unattended run rechecks the locks at removal instead.
    let run = clean(&profile, &snapshot, &policy, Trigger::Shutdown);
    assert_eq!((run.removed, run.skipped), (0, 2), "{:?}", run.details);
    for unit in COLD {
        assert!(profile.path.join(unit).exists());
    }
    crate::caches::let_go(lock);
    let run = clean(&profile, &snapshot, &policy, Trigger::Shutdown);
    assert_eq!((run.removed, run.skipped), (6, 0), "{:?}", run.details);
}

#[test]
fn what_is_left_of_a_unit_waits_while_units_are_switched_off() {
    let removals = |profile: &Profile| {
        let names = fs::read_dir(state::removals(&profile.config)).unwrap();
        names.count()
    };
    for trigger in [Trigger::Manual, Trigger::Shutdown] {
        let profile = Profile::modern();
        let policy = armed();
        let snapshot = inventory(&profile, &policy);
        let unit = in_order(&profile, &snapshot).remove(0);
        // Stopped with one file of the first unit gone.
        let gone = || {
            let removals = fs::read_dir(state::removals(&profile.config)).unwrap();
            let mut units = removals.flatten().map(|it| it.path());
            let unit = units.find(|it| it.extension().is_some_and(|it| it == "gone"));
            let empty = |it: PathBuf| fs::read_dir(it).is_ok_and(|mut it| it.next().is_none());
            unit.is_some_and(|it| empty(it.join("fingerprint")) || !it.join("fingerprint").exists())
        };
        let holder = state::Owner::assumed(&profile.config);
        let stop = |_| gone();
        let cleanup = Cleanup {
            activity: &|_| false,
            available: &|_| Ok(u64::MAX),
            expired: &stop,
            ..Cleanup::live(&holder)
        };
        let cancel = AtomicBool::new(false);
        let run = cleanup.run(&policy, &snapshot, trigger, &cancel, 60, profile.at);
        let run = run.unwrap();
        assert_eq!(run.removed, 1, "{run:?}");
        assert!(!unit.exists());
        let left = removals(&profile);
        assert!(left > 0);
        // A person, and what goes by itself: neither takes a unit now.
        let off = Policy {
            units_enabled: false,
            ..policy.clone()
        };
        clean(&profile, &snapshot, &off, trigger);
        assert_eq!(removals(&profile), left, "{trigger:?}");
        clean(&profile, &snapshot, &policy, trigger);
        assert_eq!(removals(&profile), 0, "{trigger:?}");
    }
}

#[test]
fn a_band_lets_a_waiting_build_in_between_slices_and_stops_there() {
    a_band_lets_a_build_in(|_| ());
    // The same when a busy machine has written one of them in the next second.
    a_band_lets_a_build_in(|profile| {
        let later = crate::model::now() + 5;
        profile.read_at("build/app/0000000000000002/out/app-0b", later);
    });
}
fn a_band_lets_a_build_in(used: impl Fn(&Profile)) {
    use std::sync::mpsc;
    let profile = Profile::modern();
    used(&profile);
    let policy = armed();
    let snapshot = inventory(&profile, &policy);
    // Once the first unit is gone a build starts and waits for the
    // profile's first lock, as Cargo does when it finds it taken.
    let mut order = in_order(&profile, &snapshot);
    let first = order.remove(0);
    let lock = profile.path.join(".cargo-build-lock");
    let inode = fs::metadata(&lock).unwrap().ino();
    let (got, locked) = mpsc::channel();
    let (release, held) = mpsc::channel::<()>();
    let held = std::sync::Mutex::new(Some(held));
    let build = std::cell::RefCell::new(None);
    let expired = |_| {
        if !first.exists()
            && let Some(held) = held.lock().unwrap().take()
        {
            let (lock, got) = (lock.clone(), got.clone());
            build.replace(Some(std::thread::spawn(move || {
                let file = fs::File::open(lock).unwrap();
                rustix::fs::flock(&file, rustix::fs::FlockOperation::LockExclusive).unwrap();
                got.send(()).unwrap();
                held.recv().unwrap();
            })));
            // The kernel lists who waits for which lock.
            let waits = |line: &str| line.contains("->") && line.contains(&format!(":{inode} "));
            while !fs::read_to_string("/proc/locks")
                .unwrap()
                .lines()
                .any(waits)
            {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        false
    };
    // The band lets go, and the build gets in. How long that takes is the machine's affair.
    let pause = || locked.recv_timeout(Duration::from_secs(60)).unwrap();
    // Every unit is a slice of its own here.
    let run = {
        let holder = state::Owner::assumed(&profile.config);
        let cleanup = Cleanup {
            activity: &|_| false,
            available: &|_| Ok(u64::MAX),
            expired: &expired,
            slice: Duration::ZERO,
            pause: &pause,
            ..Cleanup::live(&holder)
        };
        let cancel = AtomicBool::new(false);
        let run = cleanup.run(
            &policy,
            &snapshot,
            Trigger::Shutdown,
            &cancel,
            60,
            profile.at,
        );
        run.unwrap()
    };
    assert!(!first.exists());
    assert_eq!(order.len(), 2);
    for unit in order {
        assert!(unit.exists(), "{}", unit.display());
    }
    assert!(
        noted(
            &run,
            "removed 1 of 3 units; then yielded the profile to a build"
        ),
        "{:?}",
        run.details
    );
    release.send(()).unwrap();
    build.take().unwrap().join().unwrap();
}

#[test]
fn a_pressure_run_stops_inside_a_band_once_the_target_is_reached() {
    let profile = Profile::modern();
    // The profile itself was used an hour ago: free space never selects
    // it whole, so only its bands free space here.
    profile.write("libp.rlib");
    profile.read_at("libp.rlib", profile.at - 3600);
    let policy = armed();
    let snapshot = inventory(&profile, &policy);
    let mut order = in_order(&profile, &snapshot);
    let first = order.remove(0);
    let available = |_: &Path| Ok(if first.exists() { GIB } else { 1000 * GIB });
    let holder = state::Owner::assumed(&profile.config);
    let cleanup = Cleanup {
        activity: &|_| false,
        available: &available,
        ..Cleanup::live(&holder)
    };
    let cancel = AtomicBool::new(false);
    let run = cleanup.run(
        &policy,
        &snapshot,
        Trigger::Pressure,
        &cancel,
        60,
        profile.at,
    );
    let run = run.unwrap();
    assert_eq!(run.skipped, 0, "{:?}", run.details);
    assert!(!first.exists());
    for unit in order {
        assert!(unit.exists(), "{}", unit.display());
    }
}

#[test]
fn with_unit_pruning_off_bands_are_shown_and_never_selected() {
    let profile = Profile::modern();
    let policy = Policy {
        units_enabled: false,
        ..armed()
    };
    let snapshot = inventory(&profile, &policy);
    for trigger in [
        Trigger::Manual,
        Trigger::Shutdown,
        Trigger::Pressure,
        Trigger::Housekeeping,
    ] {
        let run = clean(&profile, &snapshot, &policy, trigger);
        assert_eq!(run.removed, 0, "{trigger:?}");
    }
    for unit in COLD {
        assert!(profile.path.join(unit).exists());
    }
    // A pinned profile holds its bands back too; a warm one does not.
    let pinned = Policy {
        excluded_projects: vec![profile.path.clone()],
        ..armed()
    };
    let planned = replan(&snapshot, &pinned, profile.at, Trigger::Manual, u64::MAX);
    let band = profile.band(&planned, Kind::CargoUnits).unwrap();
    assert_eq!(
        (band.eligible, band.reason.clone()),
        (false, Reason::Pinned)
    );
    profile.write("libp.rlib");
    let snapshot = profile.scan(&armed(), now() + 3600, true);
    assert!(snapshot.candidates.iter().all(|c| !super::band(c.kind)));
    profile.read_at("libp.rlib", profile.at - 3600);
    let snapshot = profile.scan(&armed(), profile.at, true);
    let band = profile.band(&snapshot, Kind::CargoUnits).unwrap();
    assert_eq!(
        (band.eligible, band.reason.clone()),
        (true, Reason::UnitsCold)
    );
}

#[test]
fn a_band_that_holds_something_pinned_is_left_out_whole_and_the_other_one_is_not() {
    let profile = Profile::modern();
    let shown = inventory(&profile, &armed());
    let kept = profile.path.join(COLD[0]).join("out/libpkg.rlib");
    let policy = Policy {
        excluded_projects: vec![kept.clone()],
        ..armed()
    };
    let planned = replan(&shown, &policy, profile.at, Trigger::Manual, u64::MAX);
    for path in [&profile.path, &profile.path.join("build")] {
        let planned = planned.candidates.iter().find(|c| c.path == *path);
        assert_eq!(planned.unwrap().reason, Reason::Pinned);
    }
    for trigger in [Trigger::Manual, Trigger::Shutdown, Trigger::Pressure] {
        clean(&profile, &shown, &policy, trigger);
    }
    for unit in COLD {
        assert!(profile.path.join(unit).exists(), "{unit}");
    }
    assert!(kept.exists());
    assert!(!profile.path.join("incremental/app-1abc").exists());
}

// A profile with a band of cold units inside it, as plans see them.
fn measured(name: &str, gib: u64, age_days: u64, band_gib: u64, at: u64) -> Vec<Candidate> {
    let project = format!("/home/u/Projects/{name}");
    let path = PathBuf::from(format!("{project}/target/debug"));
    let profile = Candidate {
        bytes: gib * GIB,
        newest: at - age_days * DAY,
        ..Candidate::of(&path, project, Kind::Cargo)
    };
    let band = Candidate {
        path: path.join("build"),
        kind: Kind::CargoUnits,
        bytes: band_gib * GIB,
        newest: at - 30 * DAY,
        units: Some(1),
        ..profile.clone()
    };
    vec![profile, band]
}
fn chosen(snapshot: &Snapshot) -> Vec<String> {
    let eligible = snapshot.candidates.iter().filter(|c| c.eligible);
    let mut names: Vec<_> = eligible
        .map(|c| {
            c.path
                .strip_prefix("/home/u/Projects")
                .unwrap()
                .display()
                .to_string()
        })
        .collect();
    names.sort();
    names
}

#[test]
fn a_profile_selected_whole_supersedes_its_bands_and_no_bytes_count_twice() {
    let at = 100 * DAY;
    let policy = armed();
    let scan = Some(UnitScan::new("scan", &policy));
    let mut candidates = measured("expired", 30, 20, 10, at);
    candidates.extend(measured("busy", 40, 3, 30, at));
    candidates.extend(measured("other", 30, 2, 0, at));
    candidates.pop();
    let snapshot = Snapshot {
        candidates,
        unit_scan: scan,
        ..Default::default()
    };
    let planned =
        |available_gib: u64| replan(&snapshot, &policy, at, Trigger::Manual, available_gib * GIB);
    // 100 GiB of profiles against a 64 GiB budget, but busy's band frees
    // 30 of its 40: 70 GiB is within it once expired goes by retention.
    let plan = planned(1000);
    assert_eq!(
        chosen(&plan),
        ["busy/target/debug/build", "expired/target/debug"]
    );
    let reason = |plan: &Snapshot, path: &str| {
        let band = plan.candidates.iter().find(|c| c.path.ends_with(path));
        band.unwrap().reason.clone()
    };
    assert_eq!(
        reason(&plan, "expired/target/debug/build"),
        Reason::WholeProfile
    );
    // Below the floor: 90 + 30 (expired) + 30 (busy's band) reaches the
    // 150 GiB target already.
    assert_eq!(chosen(&planned(90)), chosen(&plan));
    // At 60, 120 is projected. Busy whole adds only the 10 GiB its band
    // does not already free, so other is needed too (counting busy's 40
    // would have stopped at 160 without it); busy's band is superseded.
    let plan = planned(60);
    assert_eq!(
        chosen(&plan),
        [
            "busy/target/debug",
            "expired/target/debug",
            "other/target/debug"
        ]
    );
    assert_eq!(
        reason(&plan, "busy/target/debug/build"),
        Reason::WholeProfile
    );
    let projected: u64 = plan
        .candidates
        .iter()
        .filter(|c| c.eligible)
        .map(|c| c.bytes)
        .sum();
    assert_eq!(projected, 100 * GIB);
    // Without unit pruning, busy's 40 GiB tip the budget instead.
    let off = Policy {
        units_enabled: false,
        ..policy.clone()
    };
    let plan = replan(&snapshot, &off, at, Trigger::Manual, u64::MAX);
    assert_eq!(chosen(&plan), ["busy/target/debug", "expired/target/debug"]);
    assert_eq!(
        reason(&plan, "busy/target/debug/build"),
        Reason::WholeProfile
    );
}

#[test]
fn changing_unit_retention_or_the_warm_window_invalidates_bands_until_a_scan() {
    let at = 100 * DAY;
    let policy = armed();
    let snapshot = Snapshot {
        candidates: measured("busy", 40, 3, 30, at),
        unit_scan: Some(UnitScan::new("scan", &policy)),
        ..Default::default()
    };
    let band = |policy: &Policy| {
        let plan = replan(&snapshot, policy, at, Trigger::Manual, u64::MAX);
        let band = plan.candidates.into_iter().find(|c| super::band(c.kind));
        let band = band.unwrap();
        (band.eligible, band.reason)
    };
    assert_eq!(band(&policy), (true, Reason::UnitsCold));
    for changed in [
        Policy {
            unit_retention_days: 10,
            ..policy.clone()
        },
        Policy {
            warm_hours: 48,
            ..policy.clone()
        },
    ] {
        assert_eq!(band(&changed), (false, Reason::UnitsStale));
    }
    let other = Policy {
        retention_days: 30,
        shutdown_enabled: false,
        ..policy.clone()
    };
    assert_eq!(band(&other), (true, Reason::UnitsCold));
}

fn next_month() -> u64 {
    now() + 31 * DAY
}
#[test]
fn a_policy_saved_through_the_service_invalidates_bands_or_turns_them_on() {
    let profile = Profile::modern();
    inventory(&profile, &Policy::default());
    let storage = Storage::with_clock(profile.config.clone(), next_month).unwrap();
    let reason = |policy: &Policy| {
        assert_eq!(storage.set_policy(policy.clone()).unwrap(), *policy);
        let inventory = storage.inventory().unwrap();
        let mut bands = inventory.candidates.into_iter();
        let band = bands.find(|c| c.kind == Kind::CargoUnits).unwrap();
        assert_eq!(band.units, Some(3));
        (band.eligible, band.reason)
    };
    // A floor of 1 GiB: the service plans against this disk's own free
    // space, which must not be pressure here.
    let on = Policy {
        units_enabled: true,
        min_free_gib: 1,
        target_free_gib: 1,
        ..Policy::default()
    };
    assert_eq!(reason(&on), (true, Reason::UnitsCold));
    let longer = Policy {
        unit_retention_days: 8,
        ..on
    };
    assert_eq!(reason(&longer), (false, Reason::UnitsStale));
}
