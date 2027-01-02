use crate::{
    advise::{self, Places},
    caches::{
        COMPLETED, COMPLETED_BEFORE, Processes, RQLENS_HELPERS, SHARED_CACHES, active,
        agent_session, build_output, completed_before, completed_logs, enclosing_repository,
        native_locks, owned, owned_dirs, quality_runs, repository, shared_cache_entry, tracked,
    },
    clean,
    model::{
        Candidate, Category, Config, DAY, Held, Kind, Observed, Policy, Reason, Snapshot, Space,
        Trigger, Usage, now, plan, project_kind, revision,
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
#[cfg(test)]
pub(crate) fn scan(config: &Config, policy: &Policy, cancel: &AtomicBool) -> Result<Snapshot> {
    rescan(config, policy, cancel, None)
}
// The scheduled inventory: observation roots are measured thoroughly.
pub(crate) fn inventory(
    config: &Config,
    policy: &Policy,
    cancel: &AtomicBool,
    at: u64,
) -> Result<Snapshot> {
    let thorough = Observation::Thorough;
    scan_with_activity(
        config,
        policy,
        cancel,
        &active,
        Path::new("/proc"),
        (thorough, at),
    )
}
// A manual or pressure inventory: it reuses the thorough observation of
// `previous` while that is under a day old.
pub(crate) fn rescan(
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
    pub(crate) activity: &'a dyn Fn(Kind) -> bool,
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
    activity: &dyn Fn(Kind) -> bool,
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
            filesystem: disk,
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
        completed_before: InOldForm::default(),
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
        scanner.walk(&helpers, &helpers, Category::Shared, true)?;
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
    let available = result.filesystem.available;
    plan(&mut result, policy, started, Trigger::Manual, available);
    // Also when only what is observed was left: a walk there that is stopped has notes,
    // as one that reached its budget has, and that is no fault of the inventory.
    if cancel.load(Ordering::Relaxed) {
        stopped(&mut result);
    }
    Ok(result)
}
// Somebody has ended the inventory. Once.
pub(crate) fn stopped(snapshot: &mut Snapshot) {
    const STOPPED: &str = "Inventory stopped before its end";
    snapshot.complete = false;
    if snapshot.errors.last().is_none_or(|last| last != STOPPED) {
        snapshot.errors.truncate(MAX_ERRORS - 1);
        snapshot.errors.push(STOPPED.into());
    }
}

// Live available bytes for planning. Unknown free space is never pressure.
pub(crate) fn available(path: &Path) -> u64 {
    space(path).map_or(u64::MAX, |space| space.available)
}
// Live space on the filesystem holding `path`.
pub(crate) fn space(path: &Path) -> Result<Space> {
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
    usage: BTreeMap<(PathBuf, Category), u64>,
    cancel: &'a AtomicBool,
    deadline: Instant,
    count: usize,
    tracked: BTreeMap<PathBuf, Option<BTreeSet<PathBuf>>>,
    home: PathBuf,
    observation: Option<PathBuf>,
    partial: BTreeSet<PathBuf>,
    unreadable: BTreeMap<PathBuf, usize>,
    entry_limit: usize,
    activity: &'a dyn Fn(Kind) -> bool,
    proc: &'a Path,
    // What this user's processes use, read once for every agent session.
    processes: Option<Processes>,
    // Whether the Cargo registry's locks were free, once probed.
    registry_free: Option<bool>,
    // Candidates so far: caches, and agent sessions, each with its own limit.
    caches: usize,
    sessions: usize,
    // Logs that are complete in the form of the daemon before this one.
    completed_before: InOldForm,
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
const MAX_ERRORS: usize = 64;
const MAX_NOTES: usize = 16;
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
            self.walk(&root, &root, Category::Projects, true)?;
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
            self.candidate(&index, &cache, Kind::CargoRegistry);
        }
        let sources = self.home.join(".cargo/registry/src");
        for index in owned_dirs(&sources) {
            for path in owned_dirs(&index) {
                self.candidate(&path, &sources, Kind::CargoRegistry);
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
                    self.candidate(&session, &session, Kind::AgentScratch);
                }
            }
        }
        self.walked.push(root.into());
        self.walk(root, root, Category::AgentScratch, false)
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
            self.walk(path, path, Category::ManagedElsewhere, false)?;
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
            .filter(|row| row.category == Category::ManagedElsewhere && roots.contains(&row.path));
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
                if self.result.observation_notes.len() < MAX_NOTES {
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
            completed_before,
            ..
        } = self;
        if let Some(note) = completed_before.note() {
            // First, so that what is only observed does not push it out.
            let notes = &mut result.observation_notes;
            notes.insert(0, note);
            notes.truncate(MAX_NOTES);
        }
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
            })
            .chain(reused)
            .collect();
        result.usage.push(Usage {
            path: mount_point(&home, device),
            category: Category::NotMeasured,
            bytes: result.filesystem.used.saturating_sub(on_device),
            partial: false,
            unreadable: 0,
            measured_at: at,
        });
        result.usage.sort_by_key(|u| std::cmp::Reverse(u.bytes));
        result
    }
    fn error(&mut self, message: String) {
        if let Some(root) = &self.observation {
            self.partial.insert(root.clone());
            if self.result.observation_notes.len() < MAX_NOTES {
                self.result.observation_notes.push(message);
            }
            return;
        }
        self.result.complete = false;
        if self.result.errors.len() < MAX_ERRORS {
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
    fn bytes(&mut self, meta: &Metadata, owner: &Path, category: Category) {
        if self.first(meta) {
            let row = (owner.into(), category);
            self.count_bytes(row, meta.dev(), meta.blocks() * 512);
        }
    }
    // Bytes counted once, towards one usage row, on `device`.
    fn count_bytes(&mut self, row: (PathBuf, Category), device: u64, bytes: u64) {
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
    fn candidate(&mut self, path: &Path, project: &Path, kind: Kind) {
        if !self.slot(kind) {
            return;
        }
        let mut candidate = Candidate {
            newest: now(),
            ..Candidate::of(path, project, kind)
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
                if !removable && kind != Kind::AgentScratch {
                    self.counted(path);
                    self.caches -= 1;
                    return;
                }
                self.hold_back(&mut candidate);
            }
            Err(error) => {
                collector = None;
                candidate.reason = Reason::Held(Held::NotMeasured(error.to_string()));
                candidate.protected = true;
                self.error(format!("{}: {error}", path.display()));
                let _ = self.walk(path, project, Category::Preserved, false);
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
    fn slot(&mut self, kind: Kind) -> bool {
        let (count, limit, refusal) = match kind {
            Kind::AgentScratch => (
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
    fn collector(&mut self, path: &Path, kind: Kind) -> Option<Collector> {
        if !matches!(kind, Kind::Cargo | Kind::CargoShared) {
            return None;
        }
        let device = fs::symlink_metadata(path).ok()?.dev();
        let atime = self.units.atime;
        let mut fresh = false;
        let recorded = *self.units.recorded.entry(device).or_insert_with(|| {
            fresh = true;
            atime(path)
        });
        if fresh && !recorded && self.result.observation_notes.len() < MAX_NOTES {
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
                bytes: band.bytes,
                newest: band.newest,
                units: Some(band.units.len()),
                ..Candidate::of(&band.path, project, band.kind)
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
        kind: Kind,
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
            candidate.reason = Reason::Held(Held::Building);
            candidate.activity_blocked = true;
        }
        if (self.activity)(candidate.kind) {
            candidate.reason = Reason::Held(Held::ToolsActive);
            candidate.activity_blocked = true;
        }
        if candidate.kind == Kind::AgentScratch {
            let processes = self.processes.as_ref();
            if processes.is_none_or(|p| p.using(&candidate.path)) {
                candidate.reason = Reason::Held(Held::SessionInUse);
                candidate.activity_blocked = true;
            }
            // Outside every workspace: no checkout owns it.
            return;
        }
        if self.tracked_inside(&candidate.path) {
            candidate.reason = Reason::Held(Held::TrackedSource);
            candidate.protected = true;
        }
    }
    // Whether the native locks of a candidate's tools can be taken now. The
    // Cargo registry's two locks guard every crate alike: probed once per
    // scan, so that a Cargo starting midway cannot hold back some crates and
    // not others.
    fn lockable(&mut self, candidate: &Candidate) -> bool {
        let (kind, home) = (candidate.kind, &self.home);
        let probe = || native_locks(kind, &candidate.path, home).is_ok();
        match kind {
            Kind::CargoRegistry => *self.registry_free.get_or_insert_with(probe),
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
    fn discover(&mut self, path: &Path, owner: &mut PathBuf, category: Category) -> bool {
        if completed_logs(path) {
            self.candidate(path, owner, Kind::Logs);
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
    fn walk(
        &mut self,
        root: &Path,
        owner: &Path,
        category: Category,
        discover: bool,
    ) -> Result<()> {
        let top = fs::symlink_metadata(root)?;
        // Already counted, as another root or as a candidate.
        if !self.measured.insert((top.dev(), top.ino())) {
            return Ok(());
        }
        let walk = Walk {
            root,
            device: top.dev(),
            mount: tree::mount(root).unwrap_or(0),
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
        if dir && self.counted_before(walk, &path, &meta) {
            return vec![];
        }
        // What is mounted here is somewhere else too, and not this workspace's to lose.
        let here = |path: &Path| tree::mount(path).is_ok_and(|it| it == walk.mount);
        let discover = discover && (!dir || here(&path));
        let category = row_category(&owner, &path, discover && dir, walk.category);
        if dir && discover && self.discover(&path, &mut owner, category) {
            return vec![];
        }
        self.bytes(&meta, &owner, category);
        if !dir || self.store_links(&path) {
            return vec![];
        }
        let children = self.children(&path, room);
        let old = |it: &PathBuf| it.file_name().is_some_and(|it| it == COMPLETED_BEFORE);
        // The workspace itself is not for the daemon to clean.
        let inside = discover && walk.category == Category::Projects && path != walk.root;
        if inside && children.iter().any(old) && completed_before(&path) {
            self.completed_before.add(path);
        }
        let children = children.into_iter().rev();
        children
            .map(|child| pending(child, &owner, discover))
            .collect()
    }
    // A directory below the walk's root that an earlier root or candidate
    // already counted.
    fn counted_before(&self, walk: &Walk, path: &Path, meta: &Metadata) -> bool {
        path != walk.root && self.measured.contains(&(meta.dev(), meta.ino()))
    }
}

// Logs that nobody cleans until their producer says in the form of now that they are complete:
// the first of them, and how many there are besides.
#[derive(Default)]
struct InOldForm {
    first: Vec<PathBuf>,
    more: usize,
}
impl InOldForm {
    const NAMED: usize = 8;
    fn add(&mut self, logs: PathBuf) {
        if self.first.len() < Self::NAMED {
            self.first.push(logs);
        } else {
            self.more += 1;
        }
    }
    // What the owner reads of them.
    fn note(&self) -> Option<String> {
        let first = self.first.iter().map(|it| it.display().to_string());
        let first = first.collect::<Vec<_>>().join(", ");
        let more = match self.more {
            0 => String::new(),
            more => format!(" and {more} more"),
        };
        let note = format!(
            "Completed logs that stay until {COMPLETED} takes the place of {COMPLETED_BEFORE}: \
             {first}{more}"
        );
        (!self.first.is_empty()).then_some(note)
    }
}
// A child still to visit. Discovery stops at a repository's own data and at
// anything this user does not own.
fn pending(child: PathBuf, owner: &Path, discover: bool) -> (PathBuf, PathBuf, bool) {
    let ours = |name| name != ".git" && !clean::elsewhere(name);
    let discover = discover && child.file_name().is_none_or(ours) && owned(&child);
    (child, owner.into(), discover)
}
// What stays the same for every entry of one walk.
struct Walk<'w> {
    root: &'w Path,
    device: u64,
    mount: u64,
    category: Category,
}
// The category an entry counts under: a quality-run tree's evidence is kept
// apart from its project's own bytes.
fn row_category(owner: &Path, path: &Path, discovering: bool, category: Category) -> Category {
    if quality_runs(owner) || (discovering && quality_runs(path)) {
        Category::QualityRuns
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
// Where the filesystem holding `path` (on `device`) is mounted: its highest
// ancestor on that device.
fn mount_point(path: &Path, device: u64) -> PathBuf {
    let on_device = |p: &&Path| fs::metadata(p).is_ok_and(|meta| meta.dev() == device);
    let top = path.ancestors().take_while(on_device).last();
    top.unwrap_or(path).into()
}
// The usage row a candidate's bytes count towards. Agent sessions count
// towards their root's one row rather than a row each.
fn usage_row(path: &Path, project: &Path, kind: Kind) -> (PathBuf, Category) {
    if kind == Kind::AgentScratch {
        let root = path.parent().and_then(Path::parent).unwrap_or(path);
        return (root.into(), Category::AgentScratch);
    }
    let category = if project.to_string_lossy().contains("/.cache/") || !project_kind(kind) {
        Category::Shared
    } else {
        Category::Projects
    };
    (project.into(), category)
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
mod tests;
