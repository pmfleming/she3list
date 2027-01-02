// Cold units inside Cargo profiles still in use. One build makes a whole
// profile new, while units no build reads any more pile up inside it. Each
// profile therefore gets at most two aggregate candidates, "bands", for the
// units nobody has used for `unit_retention_days`. Which units belong to a
// band is private state (see Membership), never part of the snapshot.
use crate::{
    caches,
    model::{Candidate, DAY, Held, Kind, Pins, Policy, Reason, Snapshot},
    tree::Digest,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ffi::OsStr,
    fs::Metadata,
    path::{Component, Path, PathBuf},
};

// `CargoUnits` is `<profile>/build`: each `build/<pkg>/<16 hex>` compile unit of Cargo
// 1.100's layout. A unit holding `run/` ran a build script: Cargo does not
// rebuild its output once removed while its fingerprint remains, so such a
// unit is never part of a band. `CargoIncremental` is `<profile>/incremental`: each
// `incremental/<name>` directory of rustc sessions, in either layout.
pub(crate) fn band(kind: Kind) -> bool {
    matches!(kind, Kind::CargoUnits | Kind::CargoIncremental)
}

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
    pub(crate) fn placed(&self, kind: Kind) -> bool {
        let mut names = vec![];
        for component in self.path.components() {
            match component {
                Component::Normal(name) => names.push(name),
                _ => return false,
            }
        }
        match (kind, names.as_slice()) {
            (Kind::CargoUnits, [_, unit]) => caches::unit_hash(Path::new(unit)),
            (Kind::CargoIncremental, [_]) => true,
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
    pub kind: Kind,
    pub path: PathBuf,
    pub newest: u64,
    pub bytes: u64,
    pub units: Vec<Unit>,
}
struct Measured {
    kind: Kind,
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
        if kind == Kind::CargoUnits && names.len() == depth + 1 && names[depth] == "run" {
            measured.run = true;
        }
    }
    // The kind of unit an entry belongs to and how deep below the profile a
    // unit's own directory is, when the entry is at least that deep.
    fn placed(&self, names: &[&OsStr]) -> Option<(Kind, usize)> {
        let (kind, depth) = match names.first() {
            Some(name) if *name == "build" && self.modern => (Kind::CargoUnits, 3),
            Some(name) if *name == "incremental" => (Kind::CargoIncremental, 2),
            _ => return None,
        };
        (names.len() >= depth).then_some((kind, depth))
    }
    // A unit's own directory starts it. False when it is no unit.
    fn start(&mut self, kind: Kind, unit: &Path, path: &Path, meta: &Metadata) -> bool {
        if !meta.is_dir() || (kind == Kind::CargoUnits && !caches::unit_hash(path)) {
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
        let mut cold: BTreeMap<Kind, Vec<(u64, Unit)>> = BTreeMap::new();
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
fn directory(kind: Kind) -> &'static str {
    if kind == Kind::CargoUnits {
        "build"
    } else {
        "incremental"
    }
}
// The profile a band lies in, when its path is that band's own place.
pub(crate) fn profile_of(band: &Path, kind: Kind) -> Option<&Path> {
    let name = band.file_name()?;
    (name == directory(kind)).then_some(band.parent()?)
}

// Every band is decided before the whole candidates, by the ordinary age rule
// against unit retention. A pinned, protected or busy profile holds its bands
// back. A warm profile does not: a profile built every day is exactly where
// units nobody uses pile up, each unit is judged by its own last use, and
// removal holds the profile's locks. Bands are never selected by budgets or
// free space. Returns the bytes the selected
// bands free inside each profile, which are then no longer the profile's.
pub(crate) fn plan(
    snapshot: &mut Snapshot,
    policy: &Policy,
    pins: &Pins,
    at: u64,
) -> HashMap<PathBuf, u64> {
    let profiles: HashMap<PathBuf, Option<Held>> = (snapshot.candidates.iter())
        .filter(|c| matches!(c.kind, Kind::Cargo | Kind::CargoShared))
        .map(|c| (c.path.clone(), held(c)))
        .collect();
    let current = (snapshot.unit_scan.as_ref()).is_some_and(|scan| scan.current(policy));
    let mut freed = HashMap::<PathBuf, u64>::new();
    for c in snapshot.candidates.iter_mut().filter(|c| band(c.kind)) {
        let path = profile_of(&c.path, c.kind);
        let profile = path.and_then(|path| profiles.get(path));
        let (eligible, reason) = decide(c, profile, (policy, pins), at, current);
        c.eligible = eligible;
        c.reason = reason;
        if let (true, Some(path)) = (eligible, path) {
            *freed.entry(path.into()).or_default() += c.bytes;
        }
    }
    freed
}
// What holds a profile back from being judged, and its bands with it.
fn held(profile: &Candidate) -> Option<Held> {
    (profile.protected || profile.activity_blocked).then(|| match &profile.reason {
        Reason::Held(held) => held.clone(),
        // The flags decide, whatever is said about them.
        _ => Held::Building,
    })
}
fn decide(
    band: &Candidate,
    profile: Option<&Option<Held>>,
    (policy, pins): (&Policy, &Pins),
    at: u64,
    current: bool,
) -> (bool, Reason) {
    let Some(held) = profile else {
        return (false, Reason::ProfileNotMeasured);
    };
    if !policy.units_enabled {
        return (false, Reason::UnitsOff);
    }
    if !current {
        return (false, Reason::UnitsStale);
    }
    if pins.hold(&band.path) {
        return (false, Reason::Pinned);
    }
    if let Some(held) = held {
        return (false, Reason::ProfileHeld(held.clone()));
    }
    // Only a clock behind the scan makes cold units look recent here.
    if at.saturating_sub(band.newest) < bound(policy) {
        return (false, Reason::UnitsRecent);
    }
    (true, Reason::UnitsCold)
}
// A profile selected whole goes whole: its bands are not selected as well.
pub(crate) fn supersede(snapshot: &mut Snapshot) {
    let selected: HashSet<PathBuf> = (snapshot.candidates.iter())
        .filter(|c| c.eligible && matches!(c.kind, Kind::Cargo | Kind::CargoShared))
        .map(|c| c.path.clone())
        .collect();
    for c in snapshot.candidates.iter_mut().filter(|c| band(c.kind)) {
        if profile_of(&c.path, c.kind).is_some_and(|profile| selected.contains(profile)) {
            c.eligible = false;
            c.reason = Reason::WholeProfile;
        }
    }
}

#[cfg(test)]
mod tests;
