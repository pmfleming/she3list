use crate::{
    advise::{self, Places},
    caches::{
        CARGO_REGISTRY, Processes, RQLENS_HELPERS, SHARED_CACHES, active, agent_session,
        build_output, completed_logs, enclosing_repository, native_locks, owned, owned_dirs,
        quality_runs, repository, shared_cache_entry, tracked,
    },
    clean,
    model::{
        AGENT_SCRATCH, Candidate, Config, DAY, NOT_MEASURED, Observed, Policy, SESSION_IN_USE,
        Snapshot, Space, Trigger, Usage, now, plan, project_kind, revision,
    },
    tree::{self, Summary},
    units::{self, Collector, Membership, Unit, UnitScan},
};
use anyhow::Result;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs::{self, Metadata},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

// A quick inventory with no earlier one to reuse.
pub fn scan(config: &Config, policy: &Policy, cancel: &AtomicBool) -> Result<Snapshot> {
    rescan(config, policy, cancel, None)
}
// The scheduled inventory: observation roots are measured thoroughly.
pub fn inventory(config: &Config, policy: &Policy, cancel: &AtomicBool) -> Result<Snapshot> {
    let thorough = Observation::Thorough;
    scan_with_activity(
        config,
        policy,
        cancel,
        &active,
        Path::new("/proc"),
        (thorough, now()),
    )
}
// A manual or pressure inventory: it reuses the thorough observation of
// `previous` while that is under a day old.
pub fn rescan(
    config: &Config,
    policy: &Policy,
    cancel: &AtomicBool,
    previous: Option<&Snapshot>,
) -> Result<Snapshot> {
    let quick = Observation::Quick(previous);
    let how = (quick, now());
    scan_with_activity(config, policy, cancel, &active, Path::new("/proc"), how)
}

// How observation roots, which hold millions of entries this daemon never
// deletes (the Nix store), are measured.
#[derive(Clone, Copy)]
pub(crate) enum Observation<'a> {
    // The scheduled inventory, in the background: with a far larger budget.
    Thorough,
    // An inventory someone waits for (manual, pressure, housekeeping): the
    // rows of a thorough observation of the same roots under a day old are
    // reused as they were measured; else a walk with the quick budget.
    Quick(Option<&'a Snapshot>),
}
impl Observation<'_> {
    fn budget(self) -> Budget {
        match self {
            Self::Thorough => THOROUGH,
            Self::Quick(_) => QUICK,
        }
    }
}
// How far an observation walk may go: entries per root, time per root and
// for every root together, and the time kept back for each root still to
// come, so that the first huge root cannot leave the others unmeasured.
#[derive(Clone, Copy)]
pub(crate) struct Budget {
    pub(crate) entries: usize,
    pub(crate) per_root: Duration,
    pub(crate) total: Duration,
    pub(crate) reserve: Duration,
}
const QUICK: Budget = Budget {
    entries: 100_000,
    per_root: Duration::from_secs(5),
    total: Duration::from_secs(30),
    reserve: Duration::ZERO,
};
// The root filesystem holds about 6.7 million inodes and a cold `du` of it
// took about 8 minutes. Entries bound time, not memory: only files with
// other hard links are remembered, at most one per inode.
const THOROUGH: Budget = Budget {
    entries: 20_000_000,
    per_root: Duration::from_secs(30 * 60),
    total: Duration::from_secs(30 * 60),
    reserve: Duration::from_secs(60),
};
// A thorough observation is reused for a day: the scheduled inventory runs
// every 12 hours.
const REUSED_FOR: u64 = DAY;

// What a scan consults besides the files themselves. Tests stand in for
// each; nothing outside this crate can.
#[derive(Clone, Copy)]
pub(crate) struct Probes<'a> {
    // Whether an ecosystem's tools run.
    pub(crate) activity: &'a dyn Fn(&str) -> bool,
    // Where the processes that may use an agent session are listed.
    pub(crate) proc: &'a Path,
    // The time the scan judges last use against.
    pub(crate) at: u64,
    // Whether the filesystem holding a path records reads.
    pub(crate) atime: &'a dyn Fn(&Path) -> bool,
    // Where Nix GC roots and temporary files are, for advice.
    pub(crate) places: Places<'a>,
}
// `activity` tells whether an ecosystem's tools run; `proc` lists the
// processes that may use an agent session; `at` is the time last use is
// judged against, the clock of the run the inventory is part of.
pub(crate) fn scan_with_activity(
    config: &Config,
    policy: &Policy,
    cancel: &AtomicBool,
    activity: &dyn Fn(&str) -> bool,
    proc: &Path,
    (observation, at): (Observation, u64),
) -> Result<Snapshot> {
    let probes = Probes {
        activity,
        proc,
        at,
        atime: &records_reads,
        places: advise::system(),
    };
    scan_probed(config, policy, cancel, probes, observation)
}
pub(crate) fn scan_probed(
    config: &Config,
    policy: &Policy,
    cancel: &AtomicBool,
    probes: Probes,
    observation: Observation,
) -> Result<Snapshot> {
    let budget = observation.budget();
    scan_budgeted(config, policy, cancel, probes, (observation, budget))
}
// A filesystem mounted noatime never records a read, so a unit's last use
// cannot be known there; one whose mount flags cannot be read counts as such.
fn records_reads(path: &Path) -> bool {
    use rustix::fs::StatVfsMountFlags;
    rustix::fs::statvfs(path).is_ok_and(|fs| !fs.f_flag.contains(StatVfsMountFlags::NOATIME))
}

fn scan_budgeted(
    config: &Config,
    policy: &Policy,
    cancel: &AtomicBool,
    probes: Probes,
    (observation, budget): (Observation, Budget),
) -> Result<Snapshot> {
    config.validate()?;
    let started = probes.at;
    let revision = revision();
    let disk = space(&config.home)?;
    let device = fs::metadata(&config.home)?.dev();
    let mut scanner = Scanner {
        result: Snapshot {
            revision: revision.clone(),
            scanned_at: started,
            complete: true,
            filesystem_total: disk.total,
            filesystem_available: disk.available,
            filesystem_used: disk.used,
            ..Default::default()
        },
        device,
        on_device: 0,
        walked: vec![],
        reused: vec![],
        seen: HashSet::new(),
        measured: HashSet::new(),
        usage: BTreeMap::new(),
        cancel,
        deadline: Instant::now() + Duration::from_secs(300),
        count: 0,
        tracked: BTreeMap::new(),
        home: config.home.clone(),
        observation: None,
        partial: BTreeSet::new(),
        unreadable: BTreeMap::new(),
        entry_limit: 5_000_000,
        activity: probes.activity,
        proc: probes.proc,
        processes: None,
        registry_free: None,
        caches: 0,
        sessions: 0,
        units: Units {
            at: started,
            bound: units::bound(policy),
            atime: probes.atime,
            recorded: HashMap::new(),
            bands: 0,
            room: MAX_UNITS,
            membership: BTreeMap::new(),
        },
    };
    scanner.workspaces(&config.workspace_roots)?;
    scanner.shared_caches();
    scanner.registry();
    let helpers = config.home.join(RQLENS_HELPERS);
    if helpers.exists() {
        scanner.walk(&helpers, &helpers, "shared", true)?;
        scanner.walked.push(helpers);
    }
    // Before observation, which would otherwise count it as /tmp.
    if let Some(root) = &config.agent_scratch {
        scanner.agent_scratch(root)?;
    }
    scanner.observe(&config.observation_roots, observation, budget)?;
    let bands = std::mem::take(&mut scanner.units.membership);
    let mut result = scanner.finish();
    result.advisories = advise::advisories(probes.places, config);
    result.unit_scan = Some(UnitScan::new(&revision, policy));
    result.membership = Some(Membership {
        revision,
        scanned_at: started,
        bands,
    });
    let available = result.filesystem_available;
    plan(&mut result, policy, started, Trigger::Manual, available);
    Ok(result)
}

// Live available bytes for planning. Unknown free space is never pressure.
pub(crate) fn available(path: &Path) -> u64 {
    space(path).map_or(u64::MAX, |space| space.available)
}
// Live space on the filesystem holding `path`.
pub fn space(path: &Path) -> Result<Space> {
    let disk = rustix::fs::statvfs(path)?;
    let blocks = |count: u64| count.saturating_mul(disk.f_frsize);
    Ok(Space {
        total: blocks(disk.f_blocks),
        used: blocks(disk.f_blocks.saturating_sub(disk.f_bfree)),
        available: blocks(disk.f_bavail),
    })
}

struct Scanner<'a> {
    result: Snapshot,
    // The device of the filesystem holding home, and the bytes counted on it
    // so far: each entry once, whichever row it counts towards.
    device: u64,
    on_device: u64,
    // Roots walked whole so far. An observation root inside one is measured
    // there already.
    walked: Vec<PathBuf>,
    // Observation rows taken over from an earlier thorough inventory.
    reused: Vec<Usage>,
    // Files with other hard links already counted. Every other entry can be
    // reached only once, so remembering it would only cost memory.
    seen: HashSet<(u64, u64)>,
    // Roots of trees already counted whole: candidates and walked roots.
    measured: HashSet<(u64, u64)>,
    usage: BTreeMap<(PathBuf, String), u64>,
    cancel: &'a AtomicBool,
    deadline: Instant,
    count: usize,
    tracked: BTreeMap<PathBuf, Option<BTreeSet<PathBuf>>>,
    home: PathBuf,
    observation: Option<PathBuf>,
    partial: BTreeSet<PathBuf>,
    unreadable: BTreeMap<PathBuf, usize>,
    entry_limit: usize,
    activity: &'a dyn Fn(&str) -> bool,
    proc: &'a Path,
    // What this user's processes use, read once for every agent session.
    processes: Option<Processes>,
    // Whether the Cargo registry's locks were free, once probed.
    registry_free: Option<bool>,
    // Candidates so far: caches, and agent sessions, each with its own limit.
    caches: usize,
    sessions: usize,
    units: Units<'a>,
}
// Cold units inside Cargo profiles, gathered while their profiles are
// measured.
struct Units<'a> {
    // The scan's time, and how long a unit must be unused to be cold.
    at: u64,
    bound: u64,
    atime: &'a dyn Fn(&Path) -> bool,
    // Whether each device seen so far records reads.
    recorded: HashMap<u64, bool>,
    // Bands so far, and units the membership can still hold.
    bands: usize,
    room: usize,
    membership: BTreeMap<PathBuf, Vec<Unit>>,
}
// Each limit keeps the snapshot well inside the 16 MiB reply. Bands have
// their own limit, apart from the other caches, so that a machine with many
// profiles never loses whole caches to them: at most two per profile.
const MAX_CACHES: usize = 4096;
const MAX_SESSIONS: usize = 4096;
const MAX_BANDS: usize = 4096;
// Every band's units together, keeping the private membership file under a
// few megabytes (about 80 bytes a unit); the coldest units are kept.
const MAX_UNITS: usize = 100_000;
impl Scanner<'_> {
    fn workspaces(&mut self, roots: &[PathBuf]) -> Result<()> {
        let mut roots = roots.to_vec();
        roots.sort();
        roots.dedup();
        let mut visited = Vec::<PathBuf>::new();
        for root in roots {
            if visited.iter().any(|p| root.starts_with(p)) {
                continue;
            }
            visited.push(root.clone());
            if !root.exists() {
                continue;
            }
            self.walked.push(root.clone());
            if fs::canonicalize(&root)? != root || !owned(&root) {
                self.error(format!("Skipped unsafe workspace {}", root.display()));
                continue;
            }
            self.walk(&root, &root, "projects", true)?;
        }
        Ok(())
    }
    fn shared_caches(&mut self) {
        for (suffix, family) in SHARED_CACHES {
            let root = self.home.join(suffix);
            for path in owned_dirs(&root) {
                if shared_cache_entry(family, &path) {
                    self.candidate(&path, &root, family);
                }
            }
        }
    }
    // Cargo registry index/source checkouts remain owned by Cargo. Only cached
    // crate archives and extracted crates are reclaimable, under Cargo's locks.
    fn registry(&mut self) {
        let cache = self.home.join(".cargo/registry/cache");
        for index in owned_dirs(&cache) {
            self.candidate(&index, &cache, CARGO_REGISTRY);
        }
        let sources = self.home.join(".cargo/registry/src");
        for index in owned_dirs(&sources) {
            for path in owned_dirs(&index) {
                self.candidate(&path, &sources, CARGO_REGISTRY);
            }
        }
    }
    // Agent sessions' temporary files: every session directory is a
    // candidate, its own owner, removed only on request. Everything else
    // under the root is measured as one usage row.
    fn agent_scratch(&mut self, root: &Path) -> Result<()> {
        if !owned(root) || !root.is_dir() {
            return Ok(());
        }
        self.processes = Some(Processes::read(self.proc));
        for slug in owned_dirs(root) {
            for session in owned_dirs(&slug) {
                if agent_session(root, &session) {
                    self.candidate(&session, &session, AGENT_SCRATCH);
                }
            }
        }
        self.walked.push(root.into());
        self.walk(root, root, AGENT_SCRATCH_USAGE, false)
    }
    // These owners retain deletion policy; this daemon supplies measurement only.
    // Their traversal cannot consume the workspace discovery budget or turn
    // expected private system directories into cleanup inventory failures.
    fn observe(&mut self, roots: &[PathBuf], how: Observation, budget: Budget) -> Result<()> {
        let roots = self.observation_roots(roots);
        let at = self.result.scanned_at;
        if let Observation::Quick(previous) = how
            && let Some(previous) = reusable(previous, &roots, at)
        {
            self.reuse(previous, &roots);
            self.result.observed = previous.observed.clone();
            return Ok(());
        }
        self.result.observed = Some(Observed {
            measured_at: at,
            thorough: matches!(how, Observation::Thorough),
            roots: roots.clone(),
        });
        let total = Instant::now() + budget.total;
        for (index, path) in roots.iter().enumerate() {
            let later = u32::try_from(roots.len() - index - 1).unwrap_or(u32::MAX);
            let kept = budget.reserve.saturating_mul(later);
            let started = Instant::now();
            let share = total.checked_sub(kept).unwrap_or(started).max(started);
            self.observation = Some(path.clone());
            self.count = 0;
            self.entry_limit = budget.entries;
            self.deadline = share.min(started + budget.per_root);
            self.walk(path, path, OBSERVED, false)?;
        }
        self.observation = None;
        Ok(())
    }
    // The rows of an earlier thorough observation, as measured then. They
    // were deduplicated against that inventory's own candidates, which this
    // one measures again in the same order.
    fn reuse(&mut self, previous: &Snapshot, roots: &[PathBuf]) {
        let rows = previous
            .usage
            .iter()
            .filter(|row| row.category == OBSERVED && !row.remainder && roots.contains(&row.path));
        for row in rows {
            let device = fs::symlink_metadata(&row.path).map(|meta| meta.dev());
            if device.is_ok_and(|device| device == self.device) {
                self.on_device += row.bytes;
            }
            self.reused.push(row.clone());
        }
    }
    // The observation roots that exist and that no root walked before them
    // holds: one inside another would count its tree a second time, since
    // only a walk's own root is remembered as counted.
    fn observation_roots(&mut self, roots: &[PathBuf]) -> Vec<PathBuf> {
        let mut chosen = vec![];
        for path in roots.iter().filter(|path| path.exists()) {
            if let Some(outer) = self.walked.iter().find(|outer| path.starts_with(outer)) {
                if self.result.observation_notes.len() < 16 {
                    let (path, outer) = (path.display(), outer.display());
                    let note = format!("{path} is measured as part of {outer}");
                    self.result.observation_notes.push(note);
                }
                continue;
            }
            self.walked.push(path.clone());
            chosen.push(path.clone());
        }
        chosen
    }
    fn finish(self) -> Snapshot {
        let Self {
            mut result,
            usage,
            partial,
            unreadable,
            device,
            on_device,
            home,
            reused,
            ..
        } = self;
        let at = result.scanned_at;
        result.usage = usage
            .into_iter()
            .map(|((path, category), bytes)| Usage {
                partial: partial.contains(&path),
                unreadable: unreadable.get(&path).copied().unwrap_or_default(),
                path,
                category,
                bytes,
                measured_at: at,
                remainder: false,
            })
            .chain(reused)
            .collect();
        result.usage.push(Usage {
            path: mount_point(&home, device),
            category: NOT_MEASURED.into(),
            bytes: result.filesystem_used.saturating_sub(on_device),
            partial: false,
            unreadable: 0,
            measured_at: at,
            remainder: true,
        });
        result.usage.sort_by_key(|u| std::cmp::Reverse(u.bytes));
        result
    }
    fn error(&mut self, message: String) {
        if let Some(root) = &self.observation {
            self.partial.insert(root.clone());
            if self.result.observation_notes.len() < 16 {
                self.result.observation_notes.push(message);
            }
            return;
        }
        self.result.complete = false;
        if self.result.errors.len() < 64 {
            self.result.errors.push(message);
        }
    }
    fn io_error(&mut self, path: &Path, error: std::io::Error) {
        if error.kind() == std::io::ErrorKind::PermissionDenied
            && let Some(root) = &self.observation
        {
            self.partial.insert(root.clone());
            *self.unreadable.entry(root.clone()).or_default() += 1;
        } else {
            self.error(format!("{}: {error}", path.display()));
        }
    }
    fn bytes(&mut self, meta: &Metadata, owner: &Path, category: &str) {
        if self.first(meta) {
            let row = (owner.into(), category.into());
            self.count_bytes(row, meta.dev(), meta.blocks() * 512);
        }
    }
    // Bytes counted once, towards one usage row, on `device`.
    fn count_bytes(&mut self, row: (PathBuf, String), device: u64, bytes: u64) {
        *self.usage.entry(row).or_default() += bytes;
        if device == self.device {
            self.on_device += bytes;
        }
    }
    // Whether an entry's blocks are counted here. Only a file with other hard
    // links can be reached twice, so only those are remembered; whole trees
    // reached twice are skipped by their root (see `measured`).
    fn first(&mut self, meta: &Metadata) -> bool {
        meta.is_dir() || meta.nlink() <= 1 || self.seen.insert((meta.dev(), meta.ino()))
    }
    // Remember a directory whose whole tree has been counted.
    fn counted(&mut self, path: &Path) {
        if let Ok(meta) = fs::symlink_metadata(path) {
            self.measured.insert((meta.dev(), meta.ino()));
        }
    }
    fn candidate(&mut self, path: &Path, project: &Path, kind: &str) {
        if !self.slot(kind) {
            return;
        }
        let mut candidate = Candidate {
            path: path.into(),
            project: project.into(),
            kind: kind.into(),
            newest: now(),
            ..Default::default()
        };
        let mut collector = self.collector(path, kind);
        match self.measure(path, kind, collector.as_mut()) {
            Ok((summary, removable)) => {
                candidate.newest = summary.newest;
                candidate.fingerprint = summary.fingerprint;
                candidate.bytes = summary.bytes;
                // A candidate's tree is on its own root's device.
                let device = fs::symlink_metadata(path).map_or(0, |meta| meta.dev());
                self.count_bytes(usage_row(path, project, kind), device, summary.bytes);
                // Nothing a cleanup would remove: only the lock files and
                // markers it keeps, and empty directories (a cache already
                // cleaned). Measured, never offered, until written to again.
                // An agent session's own directory goes with it.
                if !removable && kind != AGENT_SCRATCH {
                    self.counted(path);
                    self.caches -= 1;
                    return;
                }
                self.hold_back(&mut candidate);
            }
            Err(error) => {
                collector = None;
                candidate.reason = error.to_string();
                candidate.protected = true;
                self.error(format!("{}: {error}", path.display()));
                let _ = self.walk(path, project, "preserved", false);
            }
        }
        self.counted(path);
        self.result.candidates.push(candidate);
        if let Some(collector) = collector {
            self.bands(collector, project);
        }
    }
    // Room for one more candidate of `kind`, taken; caches and agent sessions
    // each have their own limit.
    fn slot(&mut self, kind: &str) -> bool {
        let (count, limit, refusal) = match kind {
            AGENT_SCRATCH => (
                &mut self.sessions,
                MAX_SESSIONS,
                "Agent session limit reached",
            ),
            _ => (&mut self.caches, MAX_CACHES, "Candidate limit reached"),
        };
        if *count >= limit {
            self.error(refusal.into());
            return false;
        }
        *count += 1;
        true
    }
    // A Cargo profile's units are measured with it, where reads are recorded.
    fn collector(&mut self, path: &Path, kind: &str) -> Option<Collector> {
        if !matches!(kind, "cargo" | "cargo-shared") {
            return None;
        }
        let device = fs::symlink_metadata(path).ok()?.dev();
        let atime = self.units.atime;
        let mut fresh = false;
        let recorded = *self.units.recorded.entry(device).or_insert_with(|| {
            fresh = true;
            atime(path)
        });
        if fresh && !recorded && self.result.observation_notes.len() < 16 {
            let note = format!(
                "No cold units measured on the filesystem holding {}: it does not record reads (noatime)",
                path.display()
            );
            self.result.observation_notes.push(note);
        }
        recorded.then(|| Collector::new(path))
    }
    // A profile's cold bands, after the profile itself. Their bytes are the
    // profile's: they add to no usage row.
    fn bands(&mut self, collector: Collector, project: &Path) {
        let (at, bound) = (self.units.at, self.units.bound);
        let (bands, limited) = collector.bands(at, bound, &mut self.units.room);
        if limited {
            self.error("Unit limit reached: the coldest units are listed".into());
        }
        for band in bands {
            if self.units.bands >= MAX_BANDS {
                self.error("Band limit reached".into());
                return;
            }
            self.units.bands += 1;
            self.result.candidates.push(Candidate {
                path: band.path.clone(),
                project: project.into(),
                kind: band.kind.into(),
                bytes: band.bytes,
                newest: band.newest,
                units: Some(band.units.len()),
                ..Default::default()
            });
            self.units.membership.insert(band.path, band.units);
        }
    }
    // One streaming traversal: nothing per entry is kept but what `units`
    // gathers. Hard links first seen by a traversal that then fails are
    // forgotten again, so the walk that measures the refused tree instead
    // still counts them. Also whether it holds anything a cleanup would
    // remove: a file, link or socket it does not keep.
    fn measure(
        &mut self,
        root: &Path,
        kind: &str,
        mut units: Option<&mut Collector>,
    ) -> Result<(Summary, bool)> {
        let bounds = (self.cancel, self.deadline);
        let mut sighted = vec![];
        let mut first = |meta: &Metadata| {
            let first = self.first(meta);
            if first {
                sighted.push((meta.dev(), meta.ino()));
            }
            first
        };
        let mut removable = false;
        let mut visit = |path: &Path, meta: &Metadata| {
            if let Some(units) = units.as_mut() {
                units.visit(path, meta);
            }
            removable = removable || !(meta.is_dir() || clean::kept(kind, root, path));
        };
        let result = tree::measure_visiting(root, kind, bounds, &mut first, &mut visit);
        if result.is_err() {
            for inode in sighted {
                self.seen.remove(&inode);
            }
        }
        result.map(|summary| (summary, removable))
    }
    // Activity holds a candidate back while it lasts; tracked source protects
    // it until a fresh scan.
    fn hold_back(&mut self, candidate: &mut Candidate) {
        if !self.lockable(candidate) {
            candidate.reason = "Active build or unavailable Cargo lock".into();
            candidate.activity_blocked = true;
        }
        if (self.activity)(&candidate.kind) {
            candidate.reason = "Active ecosystem tools".into();
            candidate.activity_blocked = true;
        }
        if candidate.kind == AGENT_SCRATCH {
            let processes = self.processes.as_ref();
            if processes.is_none_or(|p| p.using(&candidate.path)) {
                candidate.reason = SESSION_IN_USE.into();
                candidate.activity_blocked = true;
            }
            // Outside every workspace: no checkout owns it.
            return;
        }
        if self.tracked_inside(&candidate.path) {
            candidate.reason = "Tracked source or unavailable Git inventory".into();
            candidate.protected = true;
        }
    }
    // Whether the native locks of a candidate's tools can be taken now. The
    // Cargo registry's two locks guard every crate alike: probed once per
    // scan, so that a Cargo starting midway cannot hold back some crates and
    // not others.
    fn lockable(&mut self, candidate: &Candidate) -> bool {
        let (kind, home) = (candidate.kind.as_str(), &self.home);
        let probe = || native_locks(kind, &candidate.path, home).is_ok();
        match kind {
            CARGO_REGISTRY => *self.registry_free.get_or_insert_with(probe),
            _ => probe(),
        }
    }
    // A real home repository is supported; only its tracked cache paths are
    // protected. An empty .git directory is not a checkout.
    fn tracked_inside(&mut self, path: &Path) -> bool {
        let Some(repo) = enclosing_repository(path) else {
            return false;
        };
        self.tracked
            .entry(repo.into())
            .or_insert_with(|| tracked(repo).ok())
            .as_ref()
            .is_none_or(|files| files.iter().any(|p| p.starts_with(path)))
    }
    fn exhausted(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
            || Instant::now() >= self.deadline
            || self.count >= self.entry_limit
    }
    // Sorted child paths; an unreadable directory has none. Never more than
    // `room`, what the walk can still visit: a directory larger than the
    // remaining budget (/nix/store/.links holds millions) is listed only that
    // far, and the inventory is incomplete as it would have been anyway.
    fn children(&mut self, path: &Path, room: usize) -> Vec<PathBuf> {
        match listing(path, room) {
            Ok((children, all)) => {
                if !all {
                    self.error(
                        "Inventory incomplete: cancelled, time or entry budget reached".into(),
                    );
                }
                children
            }
            Err(error) => {
                self.io_error(path, error);
                vec![]
            }
        }
    }
    // An entry on the walked device, else noted and skipped.
    fn metadata(&mut self, path: &Path, device: u64) -> Option<Metadata> {
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.dev() == device => Some(meta),
            Ok(_) => {
                self.error(format!("Mount excluded: {}", path.display()));
                None
            }
            Err(error) => {
                self.io_error(path, error);
                None
            }
        }
    }
    // Whether a discovered directory became a candidate. Repositories and
    // quality-run trees own what lies below them.
    fn discover(&mut self, path: &Path, owner: &mut PathBuf, category: &str) -> bool {
        if completed_logs(path) {
            self.candidate(path, owner, "logs");
            return true;
        }
        if repository(path) {
            *owner = path.into();
        }
        if let Some(kind) = build_output(path, category) {
            self.candidate(path, owner, kind);
            return true;
        }
        if quality_runs(path) {
            *owner = path.into();
        }
        false
    }
    // The Nix store's `.links` directly inside an observation root: with
    // auto-optimise every store file is a hard link into it, reached again
    // through its store path, and listing its millions of entries cost
    // hundreds of MiB. Only its own blocks count; a file linked nowhere else
    // (garbage Nix has yet to remove) is left to "not measured".
    fn store_links(&self, path: &Path) -> bool {
        self.observation.as_deref() == path.parent()
            && path.file_name().is_some_and(|name| name == ".links")
    }
    fn walk(&mut self, root: &Path, owner: &Path, category: &str, discover: bool) -> Result<()> {
        let top = fs::symlink_metadata(root)?;
        // Already counted, as another root or as a candidate.
        if !self.measured.insert((top.dev(), top.ino())) {
            return Ok(());
        }
        let walk = Walk {
            root,
            device: top.dev(),
            category,
        };
        let mut todo = vec![(root.to_path_buf(), owner.to_path_buf(), discover)];
        while let Some((path, owner, discover)) = todo.pop() {
            if self.exhausted() {
                self.error("Inventory incomplete: cancelled, time or entry budget reached".into());
                return Ok(());
            }
            self.count += 1;
            // Every pending entry will cost one unit of the budget.
            let room = self.entry_limit.saturating_sub(self.count + todo.len());
            todo.extend(self.visit(&walk, path, owner, discover, room));
        }
        Ok(())
    }
    // One entry of a walk: counted towards its owner's row, and for a listed
    // directory its children still to visit, last first.
    fn visit(
        &mut self,
        walk: &Walk,
        path: PathBuf,
        mut owner: PathBuf,
        discover: bool,
        room: usize,
    ) -> Vec<(PathBuf, PathBuf, bool)> {
        let Some(meta) = self.metadata(&path, walk.device) else {
            return vec![];
        };
        let dir = meta.is_dir();
        if dir && path != walk.root && self.measured.contains(&(meta.dev(), meta.ino())) {
            return vec![];
        }
        let category = row_category(&owner, &path, discover && dir, walk.category);
        if dir && discover && self.discover(&path, &mut owner, category) {
            return vec![];
        }
        self.bytes(&meta, &owner, category);
        if !dir || self.store_links(&path) {
            return vec![];
        }
        let pending = |child: PathBuf| {
            let discover =
                discover && child.file_name().is_none_or(|n| n != ".git") && owned(&child);
            (child, owner.clone(), discover)
        };
        self.children(&path, room)
            .into_iter()
            .rev()
            .map(pending)
            .collect()
    }
}

// What stays the same for every entry of one walk.
struct Walk<'w> {
    root: &'w Path,
    device: u64,
    category: &'w str,
}
// The category an entry counts under: a quality-run tree's evidence is kept
// apart from its project's own bytes.
fn row_category<'c>(owner: &Path, path: &Path, discovering: bool, category: &'c str) -> &'c str {
    if quality_runs(owner) || (discovering && quality_runs(path)) {
        "quality-run evidence (preserved)"
    } else {
        category
    }
}

// The earlier inventory whose observation can stand for this one at `at`:
// thorough, of the same roots, and under a day old. A clock behind it reuses
// nothing.
fn reusable<'s>(
    previous: Option<&'s Snapshot>,
    roots: &[PathBuf],
    at: u64,
) -> Option<&'s Snapshot> {
    let observed = previous?.observed.as_ref()?;
    let age = at.checked_sub(observed.measured_at)?;
    (observed.thorough && observed.roots == roots && age < REUSED_FOR).then_some(previous?)
}
// The category of an observation root's row.
const OBSERVED: &str = "managed elsewhere";
// Where the filesystem holding `path` (on `device`) is mounted: its highest
// ancestor on that device.
fn mount_point(path: &Path, device: u64) -> PathBuf {
    let on_device = |p: &&Path| fs::metadata(p).is_ok_and(|meta| meta.dev() == device);
    let top = path.ancestors().take_while(on_device).last();
    top.unwrap_or(path).into()
}
// The usage row a candidate's bytes count towards. Agent sessions count
// towards their root's one row rather than a row each.
const AGENT_SCRATCH_USAGE: &str = "agent scratch";
fn usage_row(path: &Path, project: &Path, kind: &str) -> (PathBuf, String) {
    if kind == AGENT_SCRATCH {
        let root = path.parent().and_then(Path::parent).unwrap_or(path);
        return (root.into(), AGENT_SCRATCH_USAGE.into());
    }
    let category = if project.to_string_lossy().contains("/.cache/") || !project_kind(kind) {
        "shared"
    } else {
        "projects"
    };
    (project.into(), category.into())
}

// At most `room` sorted child paths of a directory, and whether that is all.
fn listing(path: &Path, room: usize) -> std::io::Result<(Vec<PathBuf>, bool)> {
    let mut children: Vec<_> = fs::read_dir(path)?
        .flatten()
        .map(|e| e.path())
        .take(room.saturating_add(1))
        .collect();
    let all = children.len() <= room;
    children.truncate(room);
    children.sort();
    Ok((children, all))
}

#[cfg(test)]
mod tests {
    use super::{AtomicBool, Config, Observation, Policy, QUICK, active, fs, scan};
    // A quick scan whose observation walk may visit `entries` per root.
    fn scan_limited(
        config: &Config,
        entries: usize,
        probes: super::Probes,
    ) -> crate::model::Snapshot {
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
        let row = |path: &std::path::Path, category: &str| {
            let row = result
                .usage
                .iter()
                .find(|u| u.path == path && u.category == category);
            row.map_or(0, |u| u.bytes)
        };
        assert!(
            row(&cache, "managed elsewhere") < data,
            "{:?}",
            result.usage
        );
        assert!(row(&projects, "projects") >= data);
        assert_eq!(row(&projects, "managed elsewhere"), 0);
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
        let mut rows = snapshot.usage.iter().filter(|u| u.remainder);
        let row = rows.next().unwrap();
        assert!(rows.next().is_none(), "{:?}", snapshot.usage);
        assert_eq!(row.category, crate::model::NOT_MEASURED);
        row
    }
    // Every row but the remainder: all of it is on the fixture's device.
    fn rows(snapshot: &crate::model::Snapshot) -> u64 {
        let rows = snapshot.usage.iter().filter(|u| !u.remainder);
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
        assert_eq!(snapshot.filesystem_used - row.bytes, measured);
        // The band's bytes are its profile's, the hard link and the session
        // count once, and the nested root adds nothing.
        let band = snapshot.candidates.iter().find(|c| c.kind == "cargo-units");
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
        assert_eq!(limited.filesystem_used - row.bytes, rows(&limited));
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
            quick.filesystem_used - remainder(&quick).bytes,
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
            (advisories[0].subject.as_str(), advisories[0].count),
            ("dangling", 1)
        );
    }
}
