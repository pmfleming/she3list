// Cold units inside Cargo profiles still in use. One build makes a whole
// profile new, while units no build reads any more pile up inside it. Each
// profile therefore gets at most two aggregate candidates, "bands", for the
// units nobody has used for `unit_retention_days`. Which units belong to a
// band is private state (see Membership), never part of the snapshot.
use crate::{
    caches,
    model::{DAY, Policy},
    tree::Digest,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs::Metadata,
    path::{Path, PathBuf},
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
// Why a band is not selected.
pub const UNITS_OFF: &str = "Unit pruning is off";
pub const UNITS_STALE: &str = "Unit retention changed; scan again";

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
        let (kind, depth) = match names.first() {
            Some(name) if *name == "build" && self.modern => (CARGO_UNITS, 3),
            Some(name) if *name == "incremental" => (CARGO_INCREMENTAL, 2),
            _ => return,
        };
        if names.len() < depth {
            return;
        }
        let unit: PathBuf = self
            .profile
            .join(names[..depth].iter().collect::<PathBuf>());
        if names.len() == depth {
            if !meta.is_dir() || (kind == CARGO_UNITS && !caches::unit_hash(path)) {
                return;
            }
            let measured = Measured {
                kind,
                digest: Digest::new(),
                run: false,
            };
            self.units.insert(unit.clone(), measured);
        }
        let Some(measured) = self.units.get_mut(&unit) else {
            return;
        };
        measured.digest.entry(path, meta);
        if kind == CARGO_UNITS && names.len() == depth + 1 && names[depth] == "run" {
            measured.run = true;
        }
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

#[cfg(test)]
mod tests {
    use super::{CARGO_INCREMENTAL, CARGO_UNITS, Membership, UNITS_OFF};
    use crate::{
        model::{Candidate, Config, DAY, Policy, Snapshot, now},
        scan::{self, Probes},
        state, tree,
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
                profile.read_at(warm, profile.at - DAY);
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
            };
            let cancel = AtomicBool::new(false);
            scan::scan_probed(&self.config, policy, &cancel, probes).unwrap()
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
        let usage: u64 = snapshot.usage.iter().map(|u| u.bytes).sum();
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
}
