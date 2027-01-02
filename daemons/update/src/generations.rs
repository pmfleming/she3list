//! Retained NixOS systems, with immutable inventories and optional old evidence.
use crate::{
    application_releases::inventory::{Package, recorded as packages},
    config::Config,
    fs,
    policy::{Candidate, Policy, Selection, resolve},
    process::Runner,
    source::Source,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use shelllist_daemon_core::{
    field_name,
    socket::{FieldName, Refused, Rule},
};
use shelllist_daemon_tokio::frames::{refuse, say};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};
use update_api::{
    generations::{
        Change, Generation, GenerationPage, Generations, JobSeen, Listed, LocalComparison,
        NextUpdate, NoPage, PackageRow, Page, PageContent, Restart, SystemPart, Updates,
    },
    params::{GenerationParams, GenerationsParams},
    pending::AttemptOutcome,
    refusals::NoGenerations,
    runs::{JobState, Lane},
    software::{Availability, Behind},
};

const LIST_PAGE: usize = 50;
const DETAIL_PAGE: usize = 100;
const MOST_OFFSET: u32 = 10_000;
const MOST_QUERY: u32 = 200;

/// `<profile>-<id>-link`
fn link_id(name: &str, prefix: &str) -> Option<u64> {
    name.strip_prefix(prefix)?
        .strip_suffix("-link")?
        .parse()
        .ok()
}

pub fn enumerate(profile: &Path, active: &Path, booted: &Path) -> Result<Vec<Generation>> {
    let directory = profile.parent().context("system profile has no parent")?;
    let prefix = format!(
        "{}-",
        profile
            .file_name()
            .context("system profile has no filename")?
            .to_string_lossy()
    );
    let active = std::fs::canonicalize(active).ok();
    let booted = std::fs::canonicalize(booted).ok();
    let next_boot = std::fs::canonicalize(profile).ok();
    let mut result = Vec::new();
    for entry in std::fs::read_dir(directory)?.take(10000) {
        let entry = entry?;
        let Some(id) = entry.file_name().to_str().and_then(|s| link_id(s, &prefix)) else {
            continue;
        };
        let Ok(system) = std::fs::canonicalize(entry.path()) else {
            continue;
        };
        let created_at = std::fs::symlink_metadata(entry.path())
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs());
        result.push(Generation {
            id,
            active: active.as_ref() == Some(&system),
            booted: booted.as_ref() == Some(&system),
            next_boot: next_boot.as_ref() == Some(&system),
            system: system.to_string_lossy().into(),
            created_at,
        });
    }
    result.sort_by_key(|g| std::cmp::Reverse(g.id));
    // Rollback can create a new profile link to an older, identical closure.
    // Keep one Current row: prefer the profile link when applicable, otherwise
    // the newest retained link for the observed runtime closure.
    let profile_id = std::fs::read_link(profile)
        .ok()
        .and_then(|p| link_id(p.file_name()?.to_str()?, &prefix));
    let pick = |matches: fn(&Generation) -> bool| {
        result
            .iter()
            .filter(|g| matches(g))
            .max_by_key(|g| (Some(g.id) == profile_id, g.id))
            .map(|g| g.id)
    };
    let active_id = pick(|g| g.active);
    let booted_id = pick(|g| g.booted);
    let next_id = pick(|g| g.next_boot);
    for g in &mut result {
        g.active = Some(g.id) == active_id;
        g.booted = Some(g.id) == booted_id;
        g.next_boot = Some(g.id) == next_id;
    }
    Ok(result)
}

/// Bounded JSON metadata recorded inside an immutable system closure.
pub(crate) fn document<T: DeserializeOwned>(system: &Path, relative: &str) -> Result<T> {
    let path = std::fs::canonicalize(system.join(relative))?;
    Ok(serde_json::from_slice(&fs::read_bounded(
        &path,
        4 * 1024 * 1024,
        "generation metadata too large",
    )?)?)
}
fn text(system: &Path, relative: &str) -> Option<String> {
    let path = std::fs::canonicalize(system.join(relative)).ok()?;
    String::from_utf8(fs::read_bounded(&path, 4096, "generation field too large").ok()?)
        .ok()
        .map(|s| s.trim().into())
}
fn dependency_path(config: &Config, system: &str) -> PathBuf {
    config
        .state_directory
        .join("generations")
        .join(format!("{}.json", fs::hash(system.as_bytes())))
}
/// The runtime closure of a system, as it was when the system was made. Everybody may read
/// the file.
#[derive(Serialize, Deserialize)]
struct Captured {
    system: PathBuf,
    dependencies: Vec<Dependency>,
}
#[derive(Serialize, Deserialize)]
struct Dependency {
    store_path: String,
}
/// Captured runtime closure; `None` when never captured for this system.
fn dependencies(config: &Config, system: &str) -> Result<Option<Vec<String>>> {
    let captured: Option<Captured> = fs::read_json(&dependency_path(config, system))?;
    Ok(captured.map(|it| {
        it.dependencies
            .into_iter()
            .map(|it| it.store_path)
            .collect()
    }))
}
/// `needle` is already lower case.
fn contains(value: &str, needle: &str) -> bool {
    value.to_lowercase().contains(needle)
}
fn package_matches(p: &Package, needle: &str) -> bool {
    [Some(&p.name), p.version.as_ref(), p.package_id.as_ref()]
        .into_iter()
        .any(|value| contains(value.map_or("", String::as_str), needle))
}
fn local_package(p: &Package) -> bool {
    p.kind.as_deref() == Some("local-helper") || p.local_repo.is_some()
}
fn on_page(page: Page, p: &Package) -> bool {
    match page {
        Page::Local => local_package(p),
        Page::Applications => !local_package(p),
        _ => true,
    }
}
fn count(number: usize) -> u32 {
    u32::try_from(number).unwrap_or(u32::MAX)
}
/// A page of rows, with how many there are and where the next one begins.
struct Rows<T> {
    rows: Vec<T>,
    total: u32,
    next_offset: Option<u32>,
}
impl<T> Rows<T> {
    fn all(rows: Vec<T>) -> Self {
        Self {
            total: count(rows.len()),
            rows,
            next_offset: None,
        }
    }
    fn at(rows: Vec<T>, offset: u32, length: usize) -> Self {
        let first = offset as usize;
        let (total, next) = (rows.len(), first + length);
        Self {
            rows: rows.into_iter().skip(first).take(length).collect(),
            total: count(total),
            next_offset: (next < total).then_some(count(next)),
        }
    }
    /// The same rows as another thing.
    fn content(self, content: impl FnOnce(Vec<T>) -> PageContent) -> Content {
        Content {
            content: content(self.rows),
            total: self.total,
            next_offset: self.next_offset,
        }
    }
}
struct Content {
    content: PageContent,
    total: u32,
    next_offset: Option<u32>,
}
impl From<NoPage> for Content {
    fn from(why: NoPage) -> Self {
        Self {
            content: PageContent::Nothing(why),
            total: 0,
            next_offset: None,
        }
    }
}

fn repo_for(config: &Config, name: &str) -> Option<PathBuf> {
    let repo = match name {
        "update-worker" | "rebuild" | "rollback" => "update-daemon",
        "scratchpad-hyprland" => "scratchpad",
        "local-build" => "daemon-framework",
        "bar-location-integration" | "bar-battery-integration" => "bar-daemon",
        "bt-rssi-helper-system" => "bt-daemon",
        "storage-daemon" => "storage-daemon",
        value if config.manual_inputs.iter().any(|p| p == value) => value,
        _ => return None,
    };
    Some(config.user().ok()?.dir.join("Projects").join(repo))
}
/// Declared package version: evidence, never a freshness shortcut.
fn declared_version(repo: &Path) -> Option<String> {
    #[derive(Deserialize)]
    struct Manifest {
        version: String,
    }
    let cargo = text(repo, "Cargo.toml").and_then(|s| {
        let mut package = false;
        s.lines().find_map(|l| {
            let l = l.trim();
            if l.starts_with('[') {
                package = matches!(l, "[package]" | "[workspace.package]");
            }
            package
                .then_some(l)?
                .strip_prefix("version = \"")
                .and_then(|v| v.split_once('"'))
                .map(|(v, _)| v.to_owned())
        })
    });
    cargo.or_else(|| {
        let manifest: Manifest = document(repo, "package.json").ok()?;
        Some(manifest.version)
    })
}
/// What each local package of a system was built from, as the build wrote it down.
#[derive(Default, Deserialize)]
struct LocalSources {
    /// For each repository its files. The manifest that it is compared with has the same
    /// form, and its keys are sorted as they are here.
    sources: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
}
impl LocalSources {
    fn hash(&self, repo: &Path) -> Option<String> {
        let files = self.sources.get(repo.to_string_lossy().as_ref())?;
        Some(fs::hash(&serde_json::to_vec(files).ok()?))
    }
}
/// One checkout's comparison; several packages can share a checkout.
async fn local_comparison(
    config: &Config,
    runner: &Runner,
    repo: &Path,
    recorded: &LocalSources,
) -> LocalComparison {
    let source = Source { config, runner };
    let repository = repo.to_string_lossy().into_owned();
    let read = async {
        let revision = source.revision(repo).await?;
        let names = source.git_at(repo, &["ls-files", "--cached", "-z"]).await?;
        // Content hashing dominates; off the reader's task, checkouts are
        // fingerprinted side by side.
        let tracked = repo.to_owned();
        let hash = tokio::task::spawn_blocking(move || {
            Ok::<_, anyhow::Error>(fs::hash(&serde_json::to_vec(
                &crate::manifest::identities(&tracked, &names)?,
            )?))
        })
        .await??;
        let dirty = !source
            .git_at(repo, &["status", "--porcelain=v1", "--untracked-files=no"])
            .await?
            .is_empty();
        Ok::<_, anyhow::Error>(LocalComparison::Compared {
            repository: repository.clone(),
            version: declared_version(repo),
            revision,
            dirty,
            unchanged: recorded.hash(repo).map(|installed| installed == hash),
            source_hash: hash,
        })
    };
    read.await.unwrap_or_else(|error| LocalComparison::Failed {
        why: format!("{error:#}"),
        repository: repository.clone(),
    })
}

/// Search hits on the selected page, or `None` without a query or evidence.
fn matches(config: &Config, page: Page, needle: &str, g: &Generation) -> Option<u32> {
    if needle.is_empty() {
        return None;
    }
    let found = if page == Page::Libraries {
        let dependencies = dependencies(config, &g.system).ok()??;
        dependencies.iter().filter(|p| contains(p, needle)).count()
    } else {
        packages(Path::new(&g.system))?
            .iter()
            .filter(|p| package_matches(p, needle) && on_page(page, p))
            .count()
    };
    Some(count(found))
}

/// The pinned "Next update" row: what an Update would advance now, which plans
/// the worker accepts, why it cannot run, and the last or running attempt.
/// Display only; the worker recomputes all of it before it acts.
pub(crate) fn next_update(config: &Config, booted: &Path) -> NextUpdate {
    let now = crate::job::now();
    let previous = crate::pending::load(config).ok().flatten();
    let mut set = crate::pending::compute(config, now, previous.as_ref());
    if let Some(previous) = previous.filter(|previous| previous.checked_at == set.checked_at) {
        for issue in previous.errors {
            if !set.errors.contains(&issue) {
                set.errors.push(issue);
            }
        }
        set.errors.truncate(64);
    }
    let job = crate::status::job(config, Lane::System);
    let updating = matches!(&job, JobSeen::Recorded(job)
        if job.status == JobState::Running && job.operation == "update");
    let mut attempt = crate::update::last_attempt(config);
    if let Some(attempt) = &mut attempt
        && attempt.outcome == AttemptOutcome::Running
        && !updating
    {
        attempt.outcome = AttemptOutcome::Interrupted;
        attempt.error = Some(
            "The update was interrupted. Check the current generation before trying again.".into(),
        );
    }
    NextUpdate {
        plans: crate::update::plans(&set, attempt.as_ref()),
        pending: set,
        attempt,
        job,
        blocked: crate::update::refusal(config).err().map(|it| it.why),
        // The recovery itself looks at it as root, and says what it finds.
        recovery: crate::update::recovery_pending(config).unwrap_or(true),
        checked_at: crate::pending::last_check(config)
            .ok()
            .flatten()
            .map(|c| c.at),
        restart: restart(&config.active_system, booted),
    }
}

fn invalid(field: FieldName, rule: Rule) -> anyhow::Error {
    refuse(
        Refused::<NoGenerations>::Invalid { field, rule },
        "the question about the systems exceeds its bounds",
    )
}
/// Names a list of systems. Another list has another name.
fn name(generations: &[Generation]) -> String {
    let line = |g: &Generation| {
        let states = [g.active, g.booted, g.next_boot];
        format!("{} {:?} {states:?} {}\n", g.id, g.created_at, g.system)
    };
    fs::hash(generations.iter().map(line).collect::<String>().as_bytes())
}
/// The systems there are, when the question is a proper one and about this list.
fn retained(
    config: &Config,
    booted: &Path,
    query: &str,
    offset: u32,
    revision: Option<&str>,
) -> Result<(String, Vec<Generation>)> {
    if offset > MOST_OFFSET {
        let rule = Rule::Range {
            least: 0,
            most: MOST_OFFSET.into(),
        };
        return Err(invalid(field_name!("offset"), rule));
    }
    if query.len() > MOST_QUERY as usize {
        let rule = Rule::Length {
            least: 0,
            most: MOST_QUERY,
        };
        return Err(invalid(field_name!("query"), rule));
    }
    let generations = enumerate(&config.system_profile, &config.active_system, booted)?;
    let now = name(&generations);
    if revision.is_some_and(|shown| shown != now) {
        return Err(say(
            NoGenerations::Changed,
            "the list of systems is another one by now",
        ));
    }
    Ok((now, generations))
}

/// The systems that can still be started, the newest first.
pub fn list(config: &Config, params: &GenerationsParams) -> Result<Generations> {
    list_with(config, params, &config.booted_system)
}
fn list_with(config: &Config, params: &GenerationsParams, booted: &Path) -> Result<Generations> {
    let (query, offset) = (&params.query, params.offset);
    let (revision, generations) =
        retained(config, booted, query, offset, params.revision.as_deref())?;
    let needle = query.to_lowercase();
    let page = Rows::at(generations, offset, LIST_PAGE);
    let items = page.rows.into_iter().map(|generation| Listed {
        matches: matches(config, params.page, &needle, &generation),
        generation,
    });
    Ok(Generations {
        revision,
        items: items.collect(),
        total: page.total,
        next_offset: page.next_offset,
        next_update: (offset == 0).then(|| Box::new(next_update(config, booted))),
    })
}

/// One part of what is in a system.
pub async fn page(config: &Config, params: &GenerationParams) -> Result<GenerationPage> {
    page_with(config, params, &config.booted_system).await
}
async fn page_with(
    config: &Config,
    params: &GenerationParams,
    booted: &Path,
) -> Result<GenerationPage> {
    let (query, offset) = (&params.query, params.offset);
    let (revision, generations) =
        retained(config, booted, query, offset, params.revision.as_deref())?;
    let generation = generations
        .into_iter()
        .find(|g| g.id == params.generation)
        .ok_or_else(|| say(NoGenerations::NotKept, "the system is not kept any more"))?;
    let needle = query.to_lowercase();
    let mut content = match params.page {
        Page::System => system_page(config, &generation, booted),
        Page::Local | Page::Applications => {
            package_page(config, params, &generation, &needle).await
        }
        Page::Libraries => libraries_page(config, offset, &generation, &needle)?,
        Page::Changes => changes(config, &generation)?,
        Page::Locks => locks_page(config, &generation, &needle)?,
    };
    // Availability annotates the running system's complete pages only.
    let annotated = generation.active
        && matches!(
            params.page,
            Page::System | Page::Applications | Page::Changes
        )
        && !matches!(content.content, PageContent::Nothing(_));
    let updates = annotated
        .then(|| updates(config, &mut content.content))
        .transpose()?;
    Ok(GenerationPage {
        revision,
        generation,
        page: params.page,
        content: content.content,
        total: content.total,
        next_offset: content.next_offset,
        updates,
    })
}

fn system_page(config: &Config, generation: &Generation, booted: &Path) -> Content {
    let system = Path::new(&generation.system);
    let part = |name: &str, version: Option<String>, package: Option<&str>| SystemPart {
        name: name.into(),
        version,
        package: package.map(str::to_owned),
        ..SystemPart::default()
    };
    let hyprland = packages(system)
        .unwrap_or_default()
        .into_iter()
        .find(|p| p.name == "hyprland")
        .and_then(|p| p.version);
    let mut nixos = part("NixOS", text(system, "nixos-version"), None);
    let mut linux = part("Linux", kernel(system), Some("linux"));
    let hyprland = part("Hyprland", hyprland, Some("hyprland"));
    let path = part("System path", Some(generation.system.clone()), None);
    let (mut inputs, mut inputs_error, mut needed) = (Vec::new(), None, None);
    // Base inputs and restart state belong to the running configuration only.
    if generation.active {
        let restart = restart(&config.active_system, booted);
        linux.running.clone_from(&restart.booted_kernel);
        needed = Some(restart);
        match crate::upstream::report(config, crate::job::now()) {
            Ok(found) => inputs = found,
            Err(error) => inputs_error = Some(format!("{error:#}")),
        }
    }
    let mut extra = Vec::new();
    for input in inputs {
        if input.name == "nixpkgs" {
            nixos.input = Some(input);
        } else {
            let installed = input.installed.as_ref().map(|point| &point.revision);
            let version = installed.map(|it| it.chars().take(12).collect());
            extra.push(SystemPart {
                input: Some(input.clone()),
                ..part(&input.title, version, None)
            });
        }
    }
    let parts = [nixos, linux, hyprland].into_iter().chain(extra);
    Rows::all(parts.chain([path]).collect()).content(|parts| PageContent::System {
        parts,
        restart: needed,
        inputs_error,
    })
}

async fn package_page(
    config: &Config,
    params: &GenerationParams,
    generation: &Generation,
    needle: &str,
) -> Content {
    let system = Path::new(&generation.system);
    let Some(packages) = packages(system) else {
        return NoPage::NotRecorded.into();
    };
    let filtered = packages
        .into_iter()
        .filter(|p| on_page(params.page, p) && package_matches(p, needle))
        .map(|package| PackageRow {
            package: package.shown(),
            comparison: None,
            behind: None,
        })
        .collect();
    let mut page = Rows::at(filtered, params.offset, DETAIL_PAGE);
    if generation.active && params.page == Page::Local {
        compare_local(config, system, &mut page.rows).await;
    }
    page.content(PageContent::Packages)
}

/// Attach each local package's checkout comparison, one read per checkout.
async fn compare_local(config: &Config, system: &Path, rows: &mut [PackageRow]) {
    let recorded: LocalSources =
        document(system, "etc/shelllist/local-sources.json").unwrap_or_default();
    let mut runner = config.runner();
    runner.timeout = std::time::Duration::from_secs(2);
    let repos: BTreeSet<PathBuf> = rows
        .iter()
        .filter_map(|row| repo_for(config, &row.package.name))
        .collect();
    let compared: BTreeMap<PathBuf, LocalComparison> =
        futures_util::future::join_all(repos.into_iter().map(|repo| {
            let (runner, recorded) = (&runner, &recorded);
            async move {
                let comparison = local_comparison(config, runner, &repo, recorded).await;
                (repo, comparison)
            }
        }))
        .await
        .into_iter()
        .collect();
    for row in rows {
        row.comparison = Some(match repo_for(config, &row.package.name) {
            Some(repo) => compared[&repo].clone(),
            None => LocalComparison::NotMapped,
        });
    }
}

fn libraries_page(
    config: &Config,
    offset: u32,
    generation: &Generation,
    needle: &str,
) -> Result<Content> {
    let Some(mut dependencies) = dependencies(config, &generation.system)? else {
        return Ok(NoPage::NotRecorded.into());
    };
    dependencies.retain(|path| contains(path, needle));
    Ok(Rows::at(dependencies, offset, DETAIL_PAGE).content(PageContent::Libraries))
}

/// Locks describe the configuration this system runs, not old closures.
fn locks_page(config: &Config, generation: &Generation, needle: &str) -> Result<Content> {
    if !generation.active {
        return Ok(NoPage::OnlyRunning.into());
    }
    let policies = crate::package_plan::policies(config)?.1;
    let tools = crate::vendor::reports(config);
    let mut locks = match crate::locks::report(config, &policies, &tools) {
        Ok(locks) => locks,
        Err(error) => {
            return Ok(NoPage::Failed {
                why: format!("{error:#}"),
            }
            .into());
        }
    };
    mark_blocking_lock(config, &mut locks);
    locks.retain(|l| needle.is_empty() || contains(&l.name, needle));
    Ok(Rows::all(locks).content(PageContent::Locks))
}

/// Explain the lock that blocked the last failed Update.
fn mark_blocking_lock(config: &Config, locks: &mut [crate::locks::Lock]) {
    let Some(blocker) = crate::update::last_attempt(config)
        .filter(|a| a.outcome == AttemptOutcome::Failed)
        .and_then(|a| a.blocker)
    else {
        return;
    };
    let Some(name) = &blocker.lock else {
        return;
    };
    for lock in locks.iter_mut().filter(|l| &l.name == name) {
        lock.effect = Some(crate::locks::Effect {
            summary: format!(
                "Blocks the {} update",
                blocker.name.as_deref().unwrap_or("system")
            ),
            detail: blocker.reason.clone(),
        });
    }
}

/// Policies, provider observations and per-row lag for the running system.
fn updates(config: &Config, content: &mut PageContent) -> Result<Updates> {
    let policies = crate::package_plan::policies(config)?.1;
    if let Ok(ledger) = crate::availability::Ledger::load(&config.packages_directory()) {
        let now = crate::job::now();
        let lag = |id: &str, installed: Option<&str>| {
            let policy = policies.iter().find(|p| p.package == id)?;
            behind(policy, &ledger.candidates, installed, now)
        };
        match content {
            PageContent::System { parts, .. } => {
                for part in parts {
                    let id = part.package.as_ref().unwrap_or(&part.name);
                    part.behind = lag(id, part.version.as_deref());
                }
            }
            PageContent::Packages(rows) => {
                for row in rows {
                    let package = &row.package;
                    let id = package.package_id.as_ref().unwrap_or(&package.name);
                    row.behind = lag(id, package.version.as_deref());
                }
            }
            _ => {}
        }
    }
    Ok(Updates {
        availability: availability(config, &policies)
            .inspect_err(|error| tracing::warn!(error = format!("{error:#}"), "no availability"))
            .ok(),
        policies,
        tools: crate::vendor::tool_reports(config),
    })
}

fn kernel(system: &Path) -> Option<String> {
    std::fs::read_dir(system.join("kernel-modules/lib/modules"))
        .ok()
        .and_then(|mut d| d.next())
        .and_then(|r| r.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
}

/// The running system needs a reboot when any boot-time component differs
/// from the one the current system installed (as NixOS's own switch reports).
pub fn restart(active: &Path, booted: &Path) -> Restart {
    let changed: Vec<String> = ["kernel", "initrd", "kernel-modules", "systemd"]
        .into_iter()
        .filter(|name| {
            std::fs::canonicalize(active.join(name)).ok()
                != std::fs::canonicalize(booted.join(name)).ok()
        })
        .map(str::to_owned)
        .collect();
    let running = std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .ok()
        .map(|s| s.trim().to_owned());
    Restart {
        needed: !changed.is_empty(),
        changed,
        running_kernel: running,
        installed_kernel: kernel(active),
        booted_kernel: kernel(booted),
    }
}

/// Days since the provider first offered a version newer than `installed`;
/// zero when the installed version is the newest one observed.
pub(crate) fn behind(
    policy: &Policy,
    candidates: &[Candidate],
    installed: Option<&str>,
    now: u64,
) -> Option<Behind> {
    let observed: Vec<&Candidate> = candidates.iter().filter(|c| c.matches(policy)).collect();
    let latest = observed.iter().max_by_key(|c| c.sequence)?;
    let lag = |days, since| {
        Some(Behind {
            days,
            latest: latest.version.clone(),
            since,
        })
    };
    if Some(latest.version.as_str()) == installed {
        return lag(Some(0), None);
    }
    if installed.is_none() {
        return lag(None, None);
    }
    if latest.age_basis == crate::policy::AgeBasis::PackagePublication
        && let Some(installed) = observed.iter().find(|candidate| {
            Some(candidate.version.as_str()) == installed
                && candidate.age_basis == crate::policy::AgeBasis::PackagePublication
        })
    {
        let days = latest
            .available_since
            .saturating_sub(installed.available_since)
            / 86400;
        return lag(Some(days), None);
    }
    let floor = observed
        .iter()
        .filter(|c| Some(c.version.as_str()) == installed)
        .map(|c| c.sequence)
        .max()
        .unwrap_or(0);
    let since = observed
        .iter()
        .filter(|c| c.sequence > floor && Some(c.version.as_str()) != installed)
        .map(|c| c.available_since)
        .min();
    lag(since.map(|s| now.saturating_sub(s) / 86400), since)
}

/// One change, as the scripts of a rebuild and [`crate::rollback`] write it down.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Recorded {
    operation: Option<String>,
    started_at: Option<u64>,
    finished_at: Option<u64>,
    status: Option<String>,
    outcome: Option<String>,
    exit_code: Option<i32>,
    deployed: Option<bool>,
    system_before: Option<String>,
    system_after: Option<String>,
    failed_stage: Option<String>,
    error: Option<String>,
    log: Option<String>,
}
/// Of one text of a change: nobody bounds what a rebuild writes down, and the page has a limit.
const MOST_TEXT: usize = 4000;

impl From<Recorded> for Change {
    fn from(it: Recorded) -> Self {
        Self {
            operation: it.operation,
            started_at: it.started_at,
            finished_at: it.finished_at,
            status: it.status,
            outcome: it.outcome,
            exit_code: it.exit_code,
            deployed: it.deployed,
            system_before: it.system_before,
            system_after: it.system_after,
            failed_stage: it.failed_stage,
            error: it.error.map(|it| it.chars().take(MOST_TEXT).collect()),
            log: it.log,
        }
    }
}

/// Manual rebuilds and rollbacks that produced this system, newest first.
fn changes(config: &Config, generation: &Generation) -> Result<Content> {
    let history = config
        .user()?
        .dir
        .join(".local/state/nixos-rebuild/history.jsonl");
    let rebuilds = fs::read_bounded(&history, 16 * 1024 * 1024, "rebuild history too large")
        .unwrap_or_default();
    let rebuilds = String::from_utf8_lossy(&rebuilds);
    let rebuilds = rebuilds
        .lines()
        .filter_map(|line| serde_json::from_str::<Recorded>(line).ok());
    let transitions = config.state_directory.join("generations/transitions.json");
    let rollbacks = fs::read_json::<Vec<Recorded>>(&transitions).ok().flatten();
    let mut changes: Vec<Change> = rebuilds
        .chain(rollbacks.into_iter().flatten())
        .filter(|it| it.system_after.as_ref() == Some(&generation.system))
        .map(Change::from)
        .collect();
    changes.sort_by_key(|it| it.started_at.unwrap_or(0));
    changes.reverse();
    let previous_system = changes
        .iter()
        .find(|it| it.deployed == Some(true) && it.system_before != it.system_after)
        .filter(|_| generation.active)
        .and_then(|it| it.system_before.clone());
    changes.truncate(20);
    Ok(Rows::all(changes).content(|changes| PageContent::Changes {
        changes,
        previous_system,
    }))
}

/// Latest observation per configured source, plus each policy's selection.
fn availability(config: &Config, policies: &[Policy]) -> Result<Availability> {
    let ledger = crate::availability::Ledger::load(&config.packages_directory())?;
    let mut projected: Vec<Candidate> = Vec::new();
    for policy in policies.iter().take(100) {
        for source in config.package_registry.sources.keys() {
            if let Some(latest) = ledger
                .candidates
                .iter()
                .filter(|c| c.package == policy.package && c.source == *source)
                .max_by_key(|c| c.sequence)
            {
                projected.push(latest.clone());
            }
        }
        if let Selection::Selected { candidate, .. } =
            resolve(policy, &ledger.candidates, crate::job::now())?
            && !projected.contains(&candidate)
        {
            projected.push(*candidate);
        }
    }
    Ok(Availability {
        candidates: projected.into_iter().map(Candidate::shown).collect(),
        checked_at: ledger.checked_at,
        errors: ledger.errors,
    })
}

pub async fn capture(config: &Config, runner: &Runner, system: &Path) -> Result<()> {
    let system = std::fs::canonicalize(system)?;
    ensure!(
        system.starts_with("/nix/store") && crate::transaction::is_switchable(&system),
        "not a NixOS system"
    );
    let output = runner
        .run(
            "nix-store",
            &[
                "--query".as_ref(),
                "--requisites".as_ref(),
                system.as_os_str(),
            ],
        )
        .await?;
    let dependencies: Vec<_> = String::from_utf8(output)?
        .lines()
        .take(10000)
        .map(|path| Dependency {
            store_path: path.into(),
        })
        .collect();
    let path = dependency_path(config, &system.to_string_lossy());
    fs::private_directory(path.parent().context("dependency record has no parent")?)?;
    let captured = Captured {
        system,
        dependencies,
    };
    fs::write_json(&path, &captured, 0o644)
}

#[cfg(test)]
#[expect(
    clippy::disallowed_macros,
    reason = "flake.lock is JSON, as Nix writes it"
)]
mod tests;
