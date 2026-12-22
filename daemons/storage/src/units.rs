// Cold units inside Cargo profiles still in use. One build makes a whole
// profile new, while units no build reads any more pile up inside it. Each
// profile therefore gets at most two aggregate candidates, "bands", for the
// units nobody has used for `unit_retention_days`. Which units belong to a
// band is private state (see Membership), never part of the snapshot.
use crate::{
    caches,
    model::{Candidate, DAY, Policy, Snapshot},
    tree::Digest,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ffi::OsStr,
    fs::Metadata,
    path::{Component, Path, PathBuf},
};

// `<profile>/build`: each `build/<pkg>/<16 hex>` compile unit of Cargo
// 1.100's layout. A unit holding `run/` ran a build script: Cargo does not
// rebuild its output once removed while its fingerprint remains, so such a
// unit is never part of a band.
pub const CARGO_UNITS: &str = "cargo-units";
// `<profile>/incremental`: each `incremental/<name>` directory of rustc
// sessions, in either layout.
pub const CARGO_INCREMENTAL: &str = "cargo-incremental";
pub(crate) fn band(kind: &str) -> bool {
    matches!(kind, CARGO_UNITS | CARGO_INCREMENTAL)
}
// Why a band is or is not selected.
pub const UNITS_OFF: &str = "Unit pruning is off";
pub const UNITS_STALE: &str = "Unit retention changed; scan again";
pub const UNITS_COLD: &str = "Units unused past unit retention";
pub const UNITS_RECENT: &str = "Units used recently";
pub const PROFILE_SELECTED: &str = "Whole profile selected";
pub const PROFILE_MISSING: &str = "Profile not measured";

// What a scan measured cold units against, and the identity their private
// membership is saved under. A changed policy keeps the snapshot's measured
// candidates under a new preview revision, so membership cannot be keyed by
// that revision.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct UnitScan {
    pub revision: String,
    pub unit_retention_days: u64,
    pub warm_hours: u64,
}
impl UnitScan {
    pub(crate) fn new(revision: &str, policy: &Policy) -> Self {
        Self {
            revision: revision.into(),
            unit_retention_days: policy.unit_retention_days,
            warm_hours: policy.warm_hours,
        }
    }
    // Whether bands measured then are cold by this policy's line too.
    pub(crate) fn current(&self, policy: &Policy) -> bool {
        (self.unit_retention_days, self.warm_hours)
            == (policy.unit_retention_days, policy.warm_hours)
    }
}
// How long a unit must be unused to be cold: unit retention, and never less
// than the warm window.
pub(crate) fn bound(policy: &Policy) -> u64 {
    (policy.unit_retention_days * DAY).max(policy.warm_hours * 3600)
}

// One cold unit: its place within its band, the fingerprint a fresh walk of
// it must still find, and the bytes removing it frees.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Unit {
    pub path: PathBuf,
    pub fingerprint: u64,
    pub bytes: u64,
}
impl Unit {
    // `<pkg>/<16 hex>` in a units band, one name in an incremental band.
    pub(crate) fn placed(&self, kind: &str) -> bool {
        let mut names = vec![];
        for component in self.path.components() {
            match component {
                Component::Normal(name) => names.push(name),
                _ => return false,
            }
        }
        match (kind, names.as_slice()) {
            (CARGO_UNITS, [_, unit]) => caches::unit_hash(Path::new(unit)),
            (CARGO_INCREMENTAL, [_]) => true,
            _ => false,
        }
    }
}
// Every band's cold units, by band path, from the scan `revision` names.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Membership {
    pub revision: String,
    pub scanned_at: u64,
    pub bands: BTreeMap<PathBuf, Vec<Unit>>,
}

// A band found by a scan, with its cold units, oldest last use first.
pub(crate) struct Band {
    pub kind: &'static str,
    pub path: PathBuf,
    pub newest: u64,
    pub bytes: u64,
    pub units: Vec<Unit>,
}
struct Measured {
    kind: &'static str,
    digest: Digest,
    // A build-script run unit.
    run: bool,
}
// Each unit of one profile, measured from the entries the profile's own
// inventory walk visits, so units cost no second walk.
pub(crate) struct Collector {
    profile: PathBuf,
    modern: bool,
    units: BTreeMap<PathBuf, Measured>,
}
impl Collector {
    pub(crate) fn new(profile: &Path) -> Self {
        Self {
            profile: profile.into(),
            modern: caches::combined_profile(profile),
            units: BTreeMap::new(),
        }
    }
    // One visited entry: a unit's own directory starts it, and everything
    // below adds to it. Anything else in build/ or incremental/ is no unit.
    pub(crate) fn visit(&mut self, path: &Path, meta: &Metadata) {
        let Ok(relative) = path.strip_prefix(&self.profile) else {
            return;
        };
        let names: Vec<&OsStr> = relative.iter().collect();
        let Some((kind, depth)) = self.placed(&names) else {
            return;
        };
        let unit: PathBuf = self
            .profile
            .join(names[..depth].iter().collect::<PathBuf>());
        if names.len() == depth && !self.start(kind, &unit, path, meta) {
            return;
        }
        let Some(measured) = self.units.get_mut(&unit) else {
            return;
        };
        measured.digest.entry(path, meta);
        if kind == CARGO_UNITS && names.len() == depth + 1 && names[depth] == "run" {
            measured.run = true;
        }
    }
    // The kind of unit an entry belongs to and how deep below the profile a
    // unit's own directory is, when the entry is at least that deep.
    fn placed(&self, names: &[&OsStr]) -> Option<(&'static str, usize)> {
        let (kind, depth) = match names.first() {
            Some(name) if *name == "build" && self.modern => (CARGO_UNITS, 3),
            Some(name) if *name == "incremental" => (CARGO_INCREMENTAL, 2),
            _ => return None,
        };
        (names.len() >= depth).then_some((kind, depth))
    }
    // A unit's own directory starts it. False when it is no unit.
    fn start(&mut self, kind: &'static str, unit: &Path, path: &Path, meta: &Metadata) -> bool {
        if !meta.is_dir() || (kind == CARGO_UNITS && !caches::unit_hash(path)) {
            return false;
        }
        let measured = Measured {
            kind,
            digest: Digest::new(),
            run: false,
        };
        self.units.insert(unit.into(), measured);
        true
    }
    // The bands of units unused for at least `bound` at `at`, never a
    // build-script run unit, and at most `room` units in all, the oldest
    // first. Whether units were left out for want of room.
    pub(crate) fn bands(self, at: u64, bound: u64, room: &mut usize) -> (Vec<Band>, bool) {
        let mut cold: BTreeMap<&'static str, Vec<(u64, Unit)>> = BTreeMap::new();
        for (path, measured) in self.units {
            let summary = measured.digest.finish();
            if measured.run || at.saturating_sub(summary.newest) < bound {
                continue;
            }
            let band = self.profile.join(directory(measured.kind));
            let Ok(place) = path.strip_prefix(&band) else {
                continue;
            };
            let unit = Unit {
                path: place.into(),
                fingerprint: summary.fingerprint,
                bytes: summary.bytes,
            };
            cold.entry(measured.kind)
                .or_default()
                .push((summary.newest, unit));
        }
        let mut limited = false;
        let mut bands = vec![];
        for (kind, mut units) in cold {
            units.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.path.cmp(&b.1.path)));
            limited |= units.len() > *room;
            units.truncate(*room);
            *room -= units.len();
            let Some(newest) = units.last().map(|(newest, _)| *newest) else {
                continue;
            };
            bands.push(Band {
                kind,
                path: self.profile.join(directory(kind)),
                newest,
                bytes: units.iter().map(|(_, unit)| unit.bytes).sum(),
                units: units.into_iter().map(|(_, unit)| unit).collect(),
            });
        }
        (bands, limited)
    }
}
// The directory a band of `kind` stands for inside its profile.
fn directory(kind: &str) -> &'static str {
    if kind == CARGO_UNITS {
        "build"
    } else {
        "incremental"
    }
}
// The profile a band lies in, when its path is that band's own place.
pub(crate) fn profile_of<'p>(band: &'p Path, kind: &str) -> Option<&'p Path> {
    let name = band.file_name()?;
    (name == directory(kind)).then_some(band.parent()?)
}

// What a band's profile decides for it: why it is held back, if it is.
struct Profile {
    held: Option<String>,
}
// Every band is decided before the whole candidates, by the ordinary age rule
// against unit retention. A pinned, protected or busy profile holds its bands
// back. A warm profile does not: a profile built every day is exactly where
// units nobody uses pile up, each unit is judged by its own last use, and
// removal holds the profile's locks. Bands are never selected by budgets or
// free space. Returns the bytes the selected
// bands free inside each profile, which are then no longer the profile's.
pub(crate) fn plan(snapshot: &mut Snapshot, policy: &Policy, at: u64) -> HashMap<PathBuf, u64> {
    let profiles: HashMap<PathBuf, Profile> = (snapshot.candidates.iter())
        .filter(|c| matches!(c.kind.as_str(), "cargo" | "cargo-shared"))
        .map(|c| {
            let held = (c.protected || c.activity_blocked).then(|| c.reason.clone());
            (c.path.clone(), Profile { held })
        })
        .collect();
    let current = (snapshot.unit_scan.as_ref()).is_some_and(|scan| scan.current(policy));
    let mut freed = HashMap::<PathBuf, u64>::new();
    for c in snapshot.candidates.iter_mut().filter(|c| band(&c.kind)) {
        let path = profile_of(&c.path, &c.kind);
        let profile = path.and_then(|path| profiles.get(path));
        let (eligible, reason) = decide(c, profile, policy, at, current);
        c.eligible = eligible;
        c.reason = reason;
        if let (true, Some(path)) = (eligible, path) {
            *freed.entry(path.into()).or_default() += c.bytes;
        }
    }
    freed
}
fn decide(
    band: &Candidate,
    profile: Option<&Profile>,
    policy: &Policy,
    at: u64,
    current: bool,
) -> (bool, String) {
    let reason = |reason: &str| (false, reason.to_string());
    let Some(profile) = profile else {
        return reason(PROFILE_MISSING);
    };
    if !policy.units_enabled {
        return reason(UNITS_OFF);
    }
    if !current {
        return reason(UNITS_STALE);
    }
    if policy.pins(&band.path) {
        return reason("Pinned project");
    }
    if let Some(held) = &profile.held {
        return (false, format!("Profile held back: {held}"));
    }
    // Only a clock behind the scan makes cold units look recent here.
    if at.saturating_sub(band.newest) < bound(policy) {
        return reason(UNITS_RECENT);
    }
    (true, UNITS_COLD.into())
}
// A profile selected whole goes whole: its bands are not selected as well.
pub(crate) fn supersede(snapshot: &mut Snapshot) {
    let selected: HashSet<PathBuf> = (snapshot.candidates.iter())
        .filter(|c| c.eligible && matches!(c.kind.as_str(), "cargo" | "cargo-shared"))
        .map(|c| c.path.clone())
        .collect();
    for c in snapshot.candidates.iter_mut().filter(|c| band(&c.kind)) {
        if profile_of(&c.path, &c.kind).is_some_and(|profile| selected.contains(profile)) {
            c.eligible = false;
            c.reason = PROFILE_SELECTED.into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CARGO_INCREMENTAL, CARGO_UNITS, Membership, PROFILE_SELECTED, UNITS_COLD, UNITS_OFF,
        UNITS_STALE, UnitScan,
    };
    use crate::{
        caches,
        clean::{Cleanup, Owners},
        model::{Candidate, Config, DAY, GIB, Policy, Run, Snapshot, Trigger, now, plan, replan},
        scan::{self, Observation, Probes},
        service::Service,
        state, tree,
    };
    use serde_json::json;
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
        pub(super) fn band<'s>(&self, snapshot: &'s Snapshot, kind: &str) -> Option<&'s Candidate> {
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
    fn a_scan_shows_each_profiles_cold_units_as_two_bands_and_keeps_their_membership_private() {
        let profile = Profile::modern();
        let snapshot = profile.scan(&Policy::default(), profile.at, true);
        let parent = snapshot
            .candidates
            .iter()
            .find(|c| c.kind == "cargo")
            .unwrap();
        let units = profile.band(&snapshot, CARGO_UNITS).unwrap();
        let incremental = profile.band(&snapshot, CARGO_INCREMENTAL).unwrap();
        assert_eq!(units.path, profile.path.join("build"));
        assert_eq!(incremental.path, profile.path.join("incremental"));
        for band in [units, incremental] {
            // Grouped under the profile's owner; off, so never selected.
            assert_eq!(band.project, parent.project);
            assert!(!band.eligible && !band.protected, "{band:?}");
            assert_eq!(band.reason, UNITS_OFF);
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
        let measured = snapshot.usage.iter().filter(|u| !u.remainder);
        let usage: u64 = measured.map(|u| u.bytes).sum();
        let projects = profile.config.workspace_roots[0].clone();
        assert_eq!(usage, freed(&projects) + binary, "{:?}", snapshot.usage);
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
            Instant::now() + Duration::from_secs(9),
        );
        for unit in &membership.bands[&units.path] {
            let path = units.path.join(&unit.path);
            let fresh = tree::tree(&path, "cargo", &cancel, deadline).unwrap();
            assert_eq!(fresh.summary.fingerprint, unit.fingerprint, "{unit:?}");
            assert_eq!(freed(&path), unit.bytes, "{unit:?}");
        }
        // Saved privately beside the snapshot, never with it.
        state::save_snapshot(&profile.config, &snapshot).unwrap();
        let saved = state::directory(&profile.config).join("units.json");
        let private: Membership = state::load(&saved).unwrap().unwrap();
        assert_eq!(private.bands.len(), 2);
        let shown = fs::read_to_string(state::directory(&profile.config).join("snapshot.json"));
        let shown = shown.unwrap();
        assert!(!shown.contains("0000000000000001") && !shown.contains("membership"));
        let parent_json = serde_json::to_value(parent).unwrap();
        assert!(parent_json.get("units").is_none());
        // A scan without cold units removes the stale membership.
        let fresh = profile.scan(&Policy::default(), now(), true);
        assert!(profile.band(&fresh, CARGO_UNITS).is_none());
        state::save_snapshot(&profile.config, &fresh).unwrap();
        assert!(!saved.exists());
    }

    #[test]
    fn a_legacy_profile_has_an_incremental_band_only() {
        let profile = Profile::legacy();
        let snapshot = profile.scan(&Policy::default(), profile.at, true);
        assert!(snapshot.candidates.iter().any(|c| c.kind == "cargo"));
        assert!(
            profile.band(&snapshot, CARGO_UNITS).is_none(),
            "{snapshot:?}"
        );
        let incremental = profile.band(&snapshot, CARGO_INCREMENTAL).unwrap();
        assert_eq!(incremental.units, Some(1));
    }

    #[test]
    fn no_band_is_measured_where_reads_are_not_recorded_or_units_are_recent() {
        let profile = Profile::modern();
        let snapshot = profile.scan(&Policy::default(), profile.at, false);
        assert!(snapshot.candidates.iter().all(|c| !super::band(&c.kind)));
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
        assert!(snapshot.candidates.iter().all(|c| !super::band(&c.kind)));
        let policy = Policy {
            unit_retention_days: 40,
            ..Policy::default()
        };
        let snapshot = profile.scan(&policy, profile.at, true);
        assert!(snapshot.candidates.iter().all(|c| !super::band(&c.kind)));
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
        let _operation = state::lock(&profile.config).unwrap();
        let cleanup = Cleanup {
            owners,
            activity: &|_| false,
            available: &|_| Ok(u64::MAX),
            ..Cleanup::live(&profile.config)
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
        state::save_snapshot(&profile.config, &snapshot).unwrap();
        snapshot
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
        let parent = snapshot.candidates.iter().find(|c| c.kind == "cargo");
        assert!(!parent.unwrap().eligible);
        for kind in [CARGO_UNITS, CARGO_INCREMENTAL] {
            let band = profile.band(&snapshot, kind).unwrap();
            assert!(band.eligible, "{band:?}");
            assert_eq!(band.reason, UNITS_COLD);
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
        // Nothing to resume, and the next scan finds no cold unit left.
        assert!(state::interrupted(&profile.config).unwrap().is_empty());
        let again = profile.scan(&policy, profile.at, true);
        assert!(again.candidates.iter().all(|c| !super::band(&c.kind)));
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
        state::save_snapshot(&profile.config, &measured).unwrap();
        let run = clean(&profile, &snapshot, &policy, Trigger::Shutdown);
        untouched(&run, "Unit membership unavailable");
        let other = Snapshot {
            membership: None,
            ..measured.clone()
        };
        let membership = state::directory(&profile.config).join("units.json");
        fs::write(&membership, "{").unwrap();
        let run = clean(&profile, &other, &policy, Trigger::Shutdown);
        untouched(&run, "Unit membership unavailable");
        assert!(!membership.exists(), "set aside");
        // Missing altogether.
        state::save_snapshot(&profile.config, &other).unwrap();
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
        let band = profile.band(&snapshot, CARGO_UNITS).unwrap();
        assert!(!band.eligible);
        assert!(band.reason.starts_with("Profile held back"), "{band:?}");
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
        drop(lock);
        let run = clean(&profile, &snapshot, &policy, Trigger::Shutdown);
        assert_eq!((run.removed, run.skipped), (6, 0), "{:?}", run.details);
    }

    #[test]
    fn a_band_lets_a_waiting_build_in_between_slices_and_stops_there() {
        use std::sync::mpsc;
        let profile = Profile::modern();
        let policy = armed();
        let snapshot = inventory(&profile, &policy);
        // Once the first unit is gone a build starts and waits for the
        // profile's first lock, as Cargo does when it finds it taken.
        let first = profile.path.join("build/app/0000000000000002");
        let lock = profile.path.join(".cargo-build-lock");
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
                std::thread::sleep(Duration::from_millis(200));
            }
            false
        };
        // Every unit is a slice of its own here.
        let run = {
            let _operation = state::lock(&profile.config).unwrap();
            let cleanup = Cleanup {
                activity: &|_| false,
                available: &|_| Ok(u64::MAX),
                expired: &expired,
                slice: Duration::ZERO,
                ..Cleanup::live(&profile.config)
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
        locked.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(!first.exists());
        for unit in [COLD[0], COLD[2]] {
            assert!(profile.path.join(unit).exists(), "{unit}");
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
        let first = profile.path.join("build/app/0000000000000002");
        let available = |_: &Path| Ok(if first.exists() { GIB } else { 1000 * GIB });
        let _operation = state::lock(&profile.config).unwrap();
        let cleanup = Cleanup {
            activity: &|_| false,
            available: &available,
            ..Cleanup::live(&profile.config)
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
        for unit in [COLD[0], COLD[2]] {
            assert!(profile.path.join(unit).exists(), "{unit}");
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
        let band = profile.band(&planned, CARGO_UNITS).unwrap();
        assert_eq!(
            (band.eligible, band.reason.as_str()),
            (false, "Pinned project")
        );
        profile.write("libp.rlib");
        let snapshot = profile.scan(&armed(), now() + 3600, true);
        assert!(snapshot.candidates.iter().all(|c| !super::band(&c.kind)));
        profile.read_at("libp.rlib", profile.at - 3600);
        let snapshot = profile.scan(&armed(), profile.at, true);
        let band = profile.band(&snapshot, CARGO_UNITS).unwrap();
        assert_eq!((band.eligible, band.reason.as_str()), (true, UNITS_COLD));
    }

    // A profile with a band of cold units inside it, as plans see them.
    fn measured(name: &str, gib: u64, age_days: u64, band_gib: u64, at: u64) -> Vec<Candidate> {
        let path = PathBuf::from(format!("/home/u/Projects/{name}/target/debug"));
        let profile = Candidate {
            path: path.clone(),
            project: format!("/home/u/Projects/{name}").into(),
            kind: "cargo".into(),
            bytes: gib * GIB,
            newest: at - age_days * DAY,
            ..Default::default()
        };
        let band = Candidate {
            path: path.join("build"),
            kind: CARGO_UNITS.into(),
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
        let planned = |available_gib: u64| {
            replan(&snapshot, &policy, at, Trigger::Manual, available_gib * GIB)
        };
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
            PROFILE_SELECTED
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
        assert_eq!(reason(&plan, "busy/target/debug/build"), PROFILE_SELECTED);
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
        assert_eq!(reason(&plan, "busy/target/debug/build"), PROFILE_SELECTED);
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
            let band = plan.candidates.into_iter().find(|c| super::band(&c.kind));
            let band = band.unwrap();
            (band.eligible, band.reason)
        };
        assert_eq!(band(&policy), (true, UNITS_COLD.into()));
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
            assert_eq!(band(&changed), (false, UNITS_STALE.into()));
        }
        let other = Policy {
            retention_days: 30,
            shutdown_enabled: false,
            ..policy.clone()
        };
        assert_eq!(band(&other), (true, UNITS_COLD.into()));
    }

    fn next_month() -> u64 {
        now() + 31 * DAY
    }
    #[test]
    fn a_policy_saved_through_the_service_invalidates_bands_or_turns_them_on() {
        let profile = Profile::modern();
        inventory(&profile, &Policy::default());
        let service = Service::with_clock(profile.config.clone(), next_month).unwrap();
        let reason = |policy: &Policy| {
            let request = serde_json::to_value(policy).unwrap();
            service.dispatch("storage.setPolicy", request).unwrap();
            let state = service.dispatch("storage.getState", json!({})).unwrap();
            let bands = state["snapshot"]["candidates"].as_array().unwrap().clone();
            let band = bands
                .into_iter()
                .find(|c| c["kind"] == CARGO_UNITS)
                .unwrap();
            assert!(band.get("membership").is_none() && band["units"] == 3);
            (band["eligible"].clone(), band["reason"].clone())
        };
        // A floor of 1 GiB: the service plans against this disk's own free
        // space, which must not be pressure here.
        let on = Policy {
            units_enabled: true,
            min_free_gib: 1,
            target_free_gib: 1,
            ..Policy::default()
        };
        assert_eq!(reason(&on), (json!(true), json!(UNITS_COLD)));
        let longer = Policy {
            unit_retention_days: 8,
            ..on
        };
        assert_eq!(reason(&longer), (json!(false), json!(UNITS_STALE)));
    }
}
