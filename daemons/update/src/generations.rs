//! Retained NixOS systems, with immutable inventories and optional old evidence.
use crate::{
    config::Config,
    fs,
    policy::{Candidate, Policy, Selection, resolve},
    process::Runner,
    source::Source,
};
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use shelllist_update_status::generations::{Generation, Query};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

const INVENTORY: &str = "etc/shelllist/application-inventory.json";
const BOOTED: &str = "/run/booted-system";
const LIST_PAGE: usize = 50;
const DETAIL_PAGE: usize = 100;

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
pub(crate) fn document(system: &Path, relative: &str) -> Result<Value> {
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
/// Recorded application inventory; absent for systems built before it existed.
fn packages(system: &Path) -> Option<Vec<Value>> {
    match document(system, INVENTORY).ok()?["packages"].take() {
        Value::Array(packages) => Some(packages),
        _ => None,
    }
}
fn dependency_path(config: &Config, system: &str) -> PathBuf {
    config
        .state_directory
        .join("generations")
        .join(format!("{}.json", fs::hash(system.as_bytes())))
}
/// Captured runtime closure; `None` when never captured for this system.
fn dependencies(config: &Config, system: &str) -> Result<Option<Vec<Value>>> {
    let Some(mut record) = fs::read_json::<Value>(&dependency_path(config, system))? else {
        return Ok(None);
    };
    match record["dependencies"].take() {
        Value::Array(dependencies) => Ok(Some(dependencies)),
        _ => bail!("Dependency inventory not recorded"),
    }
}
/// `needle` is already lower case.
fn contains(value: &Value, needle: &str) -> bool {
    value.as_str().unwrap_or("").to_lowercase().contains(needle)
}
fn package_matches(p: &Value, needle: &str) -> bool {
    ["name", "version", "package_id"]
        .iter()
        .any(|key| contains(&p[*key], needle))
}
fn local_package(p: &Value) -> bool {
    p["kind"] == "local-helper" || p["local_repo"].is_string()
}
fn on_page(page: &str, p: &Value) -> bool {
    match page {
        "local" => local_package(p),
        "applications" => !local_package(p),
        _ => true,
    }
}
/// Record `total`/`next_offset` for `rows` and return its page at `offset`.
fn paginate<T>(result: &mut Value, rows: Vec<T>, offset: usize) -> Vec<T> {
    let total = rows.len();
    result["total"] = json!(total);
    result["next_offset"] = json!((offset + DETAIL_PAGE < total).then_some(offset + DETAIL_PAGE));
    rows.into_iter().skip(offset).take(DETAIL_PAGE).collect()
}

fn repo_for(config: &Config, package: &Value) -> Option<PathBuf> {
    let name = package["name"].as_str()?;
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
        document(repo, "package.json")
            .ok()?
            .get("version")?
            .as_str()
            .map(str::to_owned)
    })
}
/// The hash of a recorded source, to compare with one made from a `BTreeMap`. The keys
/// are sorted here, because `preserve_order` of serde_json would keep the file's order.
fn recorded_hash(source: &Value) -> String {
    let mut source = source.clone();
    source.sort_all_objects();
    fs::hash(source.to_string().as_bytes())
}
/// One checkout's comparison; several packages can share a checkout.
async fn local_comparison(
    config: &Config,
    runner: &Runner,
    repo: &Path,
    recorded: &Value,
) -> Value {
    let source = Source { config, runner };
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
        let installed = &recorded["sources"][repo.to_string_lossy().as_ref()];
        let unchanged = installed
            .is_object()
            .then(|| recorded_hash(installed) == hash);
        let dirty = !source
            .git_at(repo, &["status", "--porcelain=v1", "--untracked-files=no"])
            .await?
            .is_empty();
        Ok::<_, anyhow::Error>(json!({"available":true,"repository":repo,
            "version":declared_version(repo),"revision":revision,"dirty":dirty,
            "source_hash":hash,"unchanged":unchanged}))
    };
    read.await
        .unwrap_or_else(|e| json!({"available":false,"repository":repo,"error":e.to_string()}))
}

#[derive(Serialize)]
struct Listed<'a> {
    #[serde(flatten)]
    generation: &'a Generation,
    /// Search hits on the selected page, or null without a query/evidence.
    matches: Option<usize>,
}
fn matches(config: &Config, query: &Query, needle: &str, g: &Generation) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    if query.page == "libraries" {
        let dependencies = dependencies(config, &g.system).ok()??;
        return Some(
            dependencies
                .iter()
                .filter(|p| contains(&p["store_path"], needle))
                .count(),
        );
    }
    let packages = packages(Path::new(&g.system))?;
    Some(
        packages
            .iter()
            .filter(|p| package_matches(p, needle) && on_page(&query.page, p))
            .count(),
    )
}
fn list(config: &Config, query: &Query, generations: &[Generation], revision: &str) -> Value {
    let needle = query.query.to_lowercase();
    let items: Vec<_> = generations
        .iter()
        .skip(query.offset)
        .take(LIST_PAGE)
        .map(|generation| Listed {
            generation,
            matches: matches(config, query, &needle, generation),
        })
        .collect();
    let next = query.offset + LIST_PAGE;
    let mut result = json!({"revision":revision,"items":items,"total":generations.len(),
        "next_offset":(next < generations.len()).then_some(next)});
    if query.offset == 0 {
        result["next_update"] = next_update(config, Path::new(BOOTED));
    }
    result
}

/// The pinned "Next update" row: what an Update would advance now, which plans
/// the worker accepts, why it cannot run, and the last or running attempt.
/// Display only; the worker recomputes all of it before it acts.
pub(crate) fn next_update(config: &Config, booted: &Path) -> Value {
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
    let job = crate::status::jobs(&config.state_directory.join("jobs"))
        .remove("system")
        .unwrap_or(Value::Null);
    let mut attempt = crate::update::last_attempt(config);
    if let Some(attempt) = &mut attempt
        && attempt.outcome == "running"
        && (job["status"] != "running" || job["operation"] != "update")
    {
        attempt.outcome = "interrupted".into();
        attempt.error = Some(
            "The update was interrupted. Check the current generation before trying again.".into(),
        );
    }
    let plans = crate::update::plans(&set, attempt.as_ref());
    json!({"pending":set,"plans":plans,"attempt":attempt,"job":job,
        "blocked":crate::update::refusal(config).err(),
        "recovery":crate::update::recovery_pending(config),
        "checked_at":crate::pending::last_check(config).ok().flatten().map(|c| c.at),
        "restart":restart(&config.active_system, booted)})
}

pub async fn read(config: &Config, query: Query) -> Result<Value> {
    read_with(config, query, Path::new(BOOTED)).await
}

async fn read_with(config: &Config, query: Query, booted: &Path) -> Result<Value> {
    ensure!(
        query.offset <= 10000 && query.query.len() <= 200,
        "generation query exceeds bounds"
    );
    let generations = enumerate(&config.system_profile, &config.active_system, booted)?;
    let revision = fs::hash(&serde_json::to_vec(&generations)?);
    ensure!(
        query.revision.as_ref().is_none_or(|r| r == &revision),
        "generation list changed; refresh"
    );
    let Some(id) = query.generation else {
        return Ok(list(config, &query, &generations, &revision));
    };
    let generation = generations
        .iter()
        .find(|g| g.id == id)
        .context("generation is no longer retained")?;
    let mut result = json!({"revision":revision,"generation":generation,"page":query.page,"items":[],"total":0,"next_offset":null});
    let needle = query.query.to_lowercase();
    let page = query.page.as_str();
    match page {
        "system" => system_page(config, generation, booted, &mut result),
        "local" | "applications" => {
            package_page(config, &query, generation, &needle, &mut result).await;
        }
        "libraries" => libraries_page(config, &query, generation, &needle, &mut result)?,
        "changes" => changes(config, generation, &mut result)?,
        "locks" => locks_page(config, generation, &needle, &mut result)?,
        _ => bail!("unknown generation page"),
    }
    // Availability annotates the running system's complete pages only.
    if generation.active
        && matches!(page, "system" | "applications" | "changes")
        && result["error"].is_null()
    {
        annotate_availability(config, &mut result)?;
    }
    Ok(result)
}

fn system_page(config: &Config, generation: &Generation, booted: &Path, result: &mut Value) {
    let system = Path::new(&generation.system);
    let packages = packages(system).unwrap_or_default();
    let hyprland = packages
        .iter()
        .find(|p| p["name"] == "hyprland")
        .and_then(|p| p["version"].as_str());
    result["items"] = json!([
        {"name":"NixOS","version":text(system,"nixos-version")},
        {"name":"Linux","version":kernel(system),"package":"linux"},
        {"name":"Hyprland","version":hyprland,"package":"hyprland"},
        {"name":"System path","version":generation.system}
    ]);
    if generation.active {
        current_system(config, booted, result);
    }
}

async fn package_page(
    config: &Config,
    query: &Query,
    generation: &Generation,
    needle: &str,
    result: &mut Value,
) {
    let system = Path::new(&generation.system);
    let Some(packages) = packages(system) else {
        result["error"] = json!("Inventory not recorded");
        return;
    };
    let filtered = packages
        .into_iter()
        .filter(|p| on_page(&query.page, p) && package_matches(p, needle))
        .collect();
    let mut items = paginate(result, filtered, query.offset);
    if generation.active && query.page == "local" {
        compare_local(config, system, &mut items).await;
    }
    result["items"] = json!(items);
}

/// Attach each local package's checkout comparison, one read per checkout.
async fn compare_local(config: &Config, system: &Path, items: &mut [Value]) {
    let recorded = document(system, "etc/shelllist/local-sources.json").unwrap_or(Value::Null);
    let mut runner = config.runner();
    runner.timeout = std::time::Duration::from_secs(2);
    let repos: BTreeSet<PathBuf> = items.iter().filter_map(|p| repo_for(config, p)).collect();
    let compared: BTreeMap<PathBuf, Value> =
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
    for item in items {
        item["comparison"] = match repo_for(config, item) {
            Some(repo) => compared[&repo].clone(),
            None => json!({"available":false,"reason":"Repository mapping not recorded"}),
        };
    }
}

fn libraries_page(
    config: &Config,
    query: &Query,
    generation: &Generation,
    needle: &str,
    result: &mut Value,
) -> Result<()> {
    let Some(dependencies) = dependencies(config, &generation.system)? else {
        result["error"] = json!("Dependency inventory not recorded");
        return Ok(());
    };
    let filtered = dependencies
        .into_iter()
        .filter(|v| contains(&v["store_path"], needle))
        .collect();
    result["items"] = json!(paginate(result, filtered, query.offset));
    Ok(())
}

/// Locks describe the configuration this system runs, not old closures.
fn locks_page(
    config: &Config,
    generation: &Generation,
    needle: &str,
    result: &mut Value,
) -> Result<()> {
    if !generation.active {
        result["error"] = json!("Locks describe the current configuration");
        return Ok(());
    }
    let policies = crate::package_plan::policies(config)?.1;
    let tools = crate::vendor::reports(config);
    let mut locks = match crate::locks::report(config, &policies, &tools) {
        Ok(locks) => locks,
        Err(error) => {
            result["error"] = json!(format!("{error:#}"));
            return Ok(());
        }
    };
    mark_blocking_lock(config, &mut locks);
    locks.retain(|l| needle.is_empty() || l.name.to_lowercase().contains(needle));
    result["total"] = json!(locks.len());
    result["items"] = json!(locks);
    Ok(())
}

/// Explain the lock that blocked the last failed Update.
fn mark_blocking_lock(config: &Config, locks: &mut [crate::locks::Lock]) {
    let Some(blocker) = crate::update::last_attempt(config)
        .filter(|a| a.outcome == "failed")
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
fn annotate_availability(config: &Config, result: &mut Value) -> Result<()> {
    let policies = crate::package_plan::policies(config)?.1;
    result["availability"] =
        availability(config, &policies).unwrap_or_else(|e| json!({"error":e.to_string()}));
    if let Ok(ledger) = crate::availability::Ledger::load(&config.packages_directory())
        && let Some(items) = result["items"].as_array_mut()
    {
        let now = crate::job::now();
        for item in items {
            let id = ["package_id", "package", "name"]
                .iter()
                .find_map(|key| item[*key].as_str())
                .unwrap_or_default();
            if let Some(policy) = policies.iter().find(|p| p.package == id) {
                item["behind"] = behind(policy, &ledger.candidates, item["version"].as_str(), now);
            }
        }
    }
    result["policies"] = json!(policies);
    result["vendor"] = json!(crate::vendor::reports(config));
    Ok(())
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
pub fn restart(active: &Path, booted: &Path) -> Value {
    let changed: Vec<&str> = ["kernel", "initrd", "kernel-modules", "systemd"]
        .into_iter()
        .filter(|name| {
            std::fs::canonicalize(active.join(name)).ok()
                != std::fs::canonicalize(booted.join(name)).ok()
        })
        .collect();
    let running = std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .ok()
        .map(|s| s.trim().to_owned());
    json!({"needed":!changed.is_empty(),"changed":changed,
        "running_kernel":running,"installed_kernel":kernel(active),"booted_kernel":kernel(booted)})
}

/// Base inputs and restart state belong to the running configuration only.
fn current_system(config: &Config, booted: &Path, result: &mut Value) {
    let restart = restart(&config.active_system, booted);
    let mut extra = Vec::new();
    match crate::upstream::report(config, crate::job::now()) {
        Ok(inputs) => {
            for input in inputs {
                let value = json!(input);
                if input.name == "nixpkgs" {
                    result["items"][0]["input"] = value;
                } else {
                    extra.push(json!({"name":input.title,"version":input.installed.as_ref().map(|p| &p.revision[..12.min(p.revision.len())]),"input":value}));
                }
            }
        }
        Err(error) => result["inputs_error"] = json!(format!("{error:#}")),
    }
    if let Some(items) = result["items"].as_array_mut() {
        items[1]["running"] = restart["booted_kernel"].clone();
        let at = items.len() - 1;
        items.splice(at..at, extra);
    }
    result["restart"] = restart;
}

/// Days since the provider first offered a version newer than `installed`;
/// zero when the installed version is the newest one observed.
pub(crate) fn behind(
    policy: &Policy,
    candidates: &[Candidate],
    installed: Option<&str>,
    now: u64,
) -> Value {
    let observed: Vec<&Candidate> = candidates.iter().filter(|c| c.matches(policy)).collect();
    let Some(latest) = observed.iter().max_by_key(|c| c.sequence) else {
        return Value::Null;
    };
    if Some(latest.version.as_str()) == installed {
        return json!({"days":0,"latest":latest.version,"since":null});
    }
    if installed.is_none() {
        return json!({"days":null,"latest":latest.version,"since":null});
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
        return json!({"days":days,"latest":latest.version,"since":null});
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
    json!({"days":since.map(|s| now.saturating_sub(s) / 86400),"latest":latest.version,"since":since})
}

/// Manual rebuilds and rollbacks that produced this system, newest first.
fn changes(config: &Config, generation: &Generation, result: &mut Value) -> Result<()> {
    let produced = |r: &Value| r["system_after"] == generation.system;
    let history = config
        .user()?
        .dir
        .join(".local/state/nixos-rebuild/history.jsonl");
    let mut records: Vec<Value> =
        fs::read_bounded(&history, 16 * 1024 * 1024, "rebuild history too large")
            .map(|bytes| {
                String::from_utf8_lossy(&bytes)
                    .lines()
                    .filter_map(|line| serde_json::from_str(line).ok())
                    .filter(produced)
                    .collect()
            })
            .unwrap_or_default();
    let transitions = config.state_directory.join("generations/transitions.json");
    records.extend(
        fs::read_json::<Vec<Value>>(&transitions)
            .ok()
            .flatten()
            .into_iter()
            .flatten()
            .filter(produced),
    );
    records.sort_by_key(|r| r["started_at"].as_u64().unwrap_or(0));
    records.reverse();
    if generation.active {
        result["previous_system"] = records
            .iter()
            .find(|r| r["deployed"] == true && r["system_before"] != r["system_after"])
            .map_or(Value::Null, |r| r["system_before"].clone());
    }
    records.truncate(20);
    result["items"] = json!(records);
    Ok(())
}

/// Latest observation per configured source, plus each policy's selection.
fn availability(config: &Config, policies: &[Policy]) -> Result<Value> {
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
    Ok(json!({"candidates":projected,"checked_at":ledger.checked_at,"errors":ledger.errors}))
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
        .map(|path| json!({"store_path":path,"name":null,"version":null}))
        .collect();
    let path = dependency_path(config, &system.to_string_lossy());
    fs::private_directory(path.parent().context("dependency record has no parent")?)?;
    fs::write_json(
        &path,
        &json!({"system":system,"dependencies":dependencies}),
        0o644,
    )
}

#[cfg(test)]
mod tests {
    use super::{dependency_path, enumerate, read, recorded_hash};
    use crate::fs;
    use serde_json::{Value, json};
    use shelllist_update_status::generations::Query;
    use std::os::unix::fs::symlink;

    fn query(generation: Option<u64>, page: &str, needle: &str) -> Query {
        Query {
            generation,
            page: page.into(),
            query: needle.into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_recorded_source_is_hashed_with_sorted_keys_whatever_order_the_file_has() {
        let recorded = r#"{"src/b.rs":["file",false,"2"],"a.rs":["symlink","b"]}"#;
        let sorted = br#"{"a.rs":["symlink","b"],"src/b.rs":["file",false,"2"]}"#;
        assert_eq!(
            recorded_hash(&serde_json::from_str(recorded).unwrap()),
            fs::hash(sorted)
        );
    }

    #[tokio::test]
    async fn historical_inventory_is_immutable_and_missing_evidence_is_explicit() {
        let root = tempfile::tempdir().unwrap();
        let config = crate::test_config::config(root.path());
        let current = root.path().join("current");
        let old = root.path().join("old");
        for path in [&current, &old] {
            std::fs::create_dir_all(path.join("etc/shelllist")).unwrap();
        }
        symlink(&current, &config.active_system).unwrap();
        symlink(&current, &config.system_profile).unwrap();
        symlink(&current, root.path().join("profile-11-link")).unwrap();
        symlink(&old, root.path().join("profile-2-link")).unwrap();
        std::fs::write(old.join("etc/shelllist/application-inventory.json"), br#"{"packages":[{"name":"editor","version":"1.0"},{"name":"shelllist","kind":"local-helper","version":"0.1"}]}"#).unwrap();
        let old_system = std::fs::canonicalize(&old).unwrap();
        let old_system = old_system.to_str().unwrap();
        let state = config.state_directory.join("generations");
        fs::private_directory(&state).unwrap();
        let dependencies = json!({"dependencies":[{"store_path":"/nix/store/x-glibc"},{"store_path":"/nix/store/y-zlib"}]});
        fs::write_json(&dependency_path(&config, old_system), &dependencies, 0o644).unwrap();
        let transition =
            json!({"system_after":old_system,"system_before":"/a","started_at":5,"deployed":true});
        fs::write_json(&state.join("transitions.json"), &json!([transition]), 0o644).unwrap();

        let page = |generation, page: &str, needle: &str| {
            let config = &config;
            let query = query(generation, page, needle);
            async move { read(config, query).await.unwrap() }
        };
        let found = page(Some(2), "applications", "EDIT").await;
        assert_eq!(
            (found["items"][0]["version"].clone(), found["total"].clone()),
            (json!("1.0"), json!(1))
        );
        assert!(found.get("availability").is_none() && found.get("policies").is_none());
        assert_eq!(
            page(Some(11), "applications", "").await["error"],
            "Inventory not recorded"
        );
        let local = page(Some(2), "local", "").await;
        assert_eq!(local["items"][0]["name"], "shelllist");
        assert!(local["items"][0].get("comparison").is_none());
        // Search counts per retained system; unrecorded evidence is unknown, not zero.
        let listed = page(None, "applications", "edit").await;
        // The first page carries the pinned "Next update" facts, including why it cannot run.
        let next = &listed["next_update"];
        assert_eq!(next["blocked"], "No approved rebuild yet; run rebuild once");
        assert_eq!(
            next["recovery"], false,
            "the panel offers recovery only for a journal"
        );
        assert_eq!(next["plans"], json!([]));
        assert!(
            next["pending"]["errors"][0]
                .as_str()
                .unwrap()
                .starts_with("Base inputs:")
        );
        let counts: Vec<_> = listed["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| (g["id"].clone(), g["matches"].clone()))
            .collect();
        assert_eq!(counts, [(json!(11), Value::Null), (json!(2), json!(1))]);
        assert_eq!(
            page(None, "libraries", "glibc").await["items"][1]["matches"],
            1
        );
        assert_eq!(
            page(Some(2), "libraries", "ZLIB").await["items"],
            json!([{"store_path":"/nix/store/y-zlib"}])
        );
        assert_eq!(
            page(Some(11), "libraries", "").await["error"],
            "Dependency inventory not recorded"
        );
        assert_eq!(
            page(Some(2), "changes", "").await["items"],
            json!([transition])
        );
        assert_eq!(
            page(Some(2), "system", "").await["items"][3]["version"],
            old_system
        );
        for invalid in [
            Query {
                revision: Some("stale".into()),
                ..query(Some(2), "system", "")
            },
            query(Some(2), "unknown", ""),
            query(Some(3), "system", ""),
        ] {
            assert!(read(&config, invalid).await.is_err());
        }
    }

    #[tokio::test]
    async fn current_system_page_counts_days_behind_and_compares_the_booted_kernel() {
        let root = tempfile::tempdir().unwrap();
        let config = crate::test_config::config(root.path());
        let (current, booted) = (root.path().join("current"), root.path().join("booted"));
        for (system, version) in [(&current, "6.18.63"), (&booted, "6.18.60")] {
            std::fs::create_dir_all(system.join("kernel-modules/lib/modules").join(version))
                .unwrap();
            std::fs::write(system.join("kernel"), version).unwrap();
        }
        symlink(&current, &config.active_system).unwrap();
        symlink(&current, &config.system_profile).unwrap();
        symlink(&current, root.path().join("profile-3-link")).unwrap();
        std::fs::create_dir_all(&config.flake_directory).unwrap();
        let rev = |c: &str| c.repeat(40);
        let lock = json!({"version":7,"root":"root","nodes":{
            "root":{"inputs":{"nixpkgs":"nixpkgs","home-manager":"hm"}},
            "nixpkgs":{"original":{"type":"github","owner":"NixOS","repo":"nixpkgs","ref":"nixos-26.05"},
                "locked":{"type":"github","owner":"NixOS","repo":"nixpkgs","rev":rev("a"),"lastModified":10*86400}},
            "hm":{"original":{"type":"github","owner":"nix-community","repo":"home-manager","ref":"release-26.05"},
                "locked":{"type":"github","owner":"nix-community","repo":"home-manager","rev":rev("b"),"lastModified":20*86400}}}});
        fs::write_json(&config.flake_directory.join("flake.lock"), &lock, 0o644).unwrap();
        let mut ledger = crate::upstream::Ledger::default();
        let observed = json!({"type":"github","owner":"NixOS","repo":"nixpkgs","rev":rev("c"),"lastModified":122*86400,"narHash":"sha256-x"});
        ledger
            .record("nixpkgs", "github:NixOS/nixpkgs/nixos-26.05", &observed, 1)
            .unwrap();
        ledger.save(&config.packages_directory()).unwrap();
        let page = super::read_with(&config, query(Some(3), "system", ""), &booted)
            .await
            .unwrap();
        let items = page["items"].as_array().unwrap();
        let names: Vec<_> = items.iter().map(|i| i["name"].as_str().unwrap()).collect();
        assert_eq!(
            names,
            ["NixOS", "Linux", "Hyprland", "Home Manager", "System path"]
        );
        assert_eq!(items[0]["input"]["behind_days"], 112);
        assert_eq!(items[0]["input"]["channel"], "stable");
        assert_eq!(items[0]["input"]["latest"]["at"], 122 * 86400);
        assert_eq!(items[3]["input"]["behind_days"], Value::Null);
        assert_eq!(items[3]["input"]["follows"], "release-26.05");
        assert_eq!(
            (items[1]["version"].clone(), items[1]["running"].clone()),
            (json!("6.18.63"), json!("6.18.60"))
        );
        assert_eq!(page["restart"]["needed"], true);
        assert_eq!(
            page["restart"]["changed"],
            json!(["kernel", "kernel-modules"])
        );
        // The same closure booted: no restart; a missing lock never hides the page.
        let same = super::read_with(&config, query(Some(3), "system", ""), &current)
            .await
            .unwrap();
        assert_eq!(same["restart"]["needed"], false);
        std::fs::remove_file(config.flake_directory.join("flake.lock")).unwrap();
        let unlocked = read(&config, query(Some(3), "system", "")).await.unwrap();
        assert!(unlocked["inputs_error"].is_string());
        assert_eq!(unlocked["items"].as_array().unwrap().len(), 4);
    }

    #[tokio::test]
    async fn locks_page_lists_pins_and_patches_of_the_current_configuration_only() {
        let root = tempfile::tempdir().unwrap();
        let config = crate::test_config::config(root.path());
        for name in ["current", "old"] {
            std::fs::create_dir_all(root.path().join(name)).unwrap();
        }
        symlink(root.path().join("current"), &config.active_system).unwrap();
        symlink(root.path().join("current"), &config.system_profile).unwrap();
        symlink(
            root.path().join("current"),
            root.path().join("profile-3-link"),
        )
        .unwrap();
        symlink(root.path().join("old"), root.path().join("profile-2-link")).unwrap();
        let flake = &config.flake_directory;
        std::fs::create_dir_all(flake.join("lib")).unwrap();
        std::fs::create_dir_all(flake.join(".git")).unwrap();
        let rev = "4".repeat(40);
        let lock = json!({"version":7,"root":"root","nodes":{"root":{"inputs":{"crane":"crane"}},
            "crane":{"original":{"type":"github","owner":"o","repo":"crane","rev":rev},
                "locked":{"type":"github","owner":"o","repo":"crane","rev":rev,"lastModified":7}}}});
        fs::write_json(&flake.join("flake.lock"), &lock, 0o644).unwrap();
        std::fs::write(
            flake.join("lib/greeter.nix"),
            "pkgs.tuigreet.overrideAttrs (o: { patches = [ ./a.patch ]; })",
        )
        .unwrap();
        std::fs::write(
            flake.join(".git/hidden.nix"),
            "pkgs.x.overrideAttrs (o: {})",
        )
        .unwrap();
        std::fs::write(
            flake.join("update-locks.json"),
            r#"{"schema_version":1,"locks":[{"what":"tuigreet","why":"Hide fingerprint prompt"}]}"#,
        )
        .unwrap();
        let page = read(&config, query(Some(3), "locks", "")).await.unwrap();
        let items = page["items"].as_array().unwrap();
        let found: Vec<_> = items
            .iter()
            .map(|l| (l["name"].as_str().unwrap(), l["kind"].as_str().unwrap()))
            .collect();
        assert_eq!(
            found,
            [("crane", "pinned-commit"), ("tuigreet", "local-patch")]
        );
        assert_eq!(items[0]["since"], 7);
        assert_eq!(items[0]["declaration"], Value::Null);
        assert_eq!(items[1]["file"], "lib/greeter.nix");
        assert_eq!(items[1]["declaration"]["why"], "Hide fingerprint prompt");
        assert_eq!(page["total"], 2);
        assert_eq!(
            read(&config, query(Some(3), "locks", "TUI")).await.unwrap()["total"],
            1
        );
        let old = read(&config, query(Some(2), "locks", "")).await.unwrap();
        assert_eq!(old["error"], "Locks describe the current configuration");
    }

    #[test]
    fn package_days_count_from_the_first_newer_version() {
        use crate::test_packages::{candidate, policy};
        let mut versions = [
            candidate("1.0", 10),
            candidate("1.1", 12),
            candidate("1.2", 14),
        ];
        assert_eq!(
            super::behind(&policy(), &versions, Some("1.0"), 20 * 86400)["days"],
            4
        );
        for version in &mut versions {
            version.age_basis = crate::policy::AgeBasis::FirstObservation;
        }
        let observed = |installed| super::behind(&policy(), &versions, installed, 20 * 86400);
        assert_eq!(observed(Some("1.2"))["days"], 0);
        assert_eq!(observed(Some("1.0"))["days"], 8);
        assert_eq!(observed(Some("1.1"))["days"], 6);
        assert_eq!(observed(None)["latest"], "1.2");
        assert!(observed(None)["days"].is_null());
        assert_eq!(super::behind(&policy(), &[], Some("1.0"), 0), Value::Null);
    }

    #[test]
    fn all_retained_generations_and_divergent_runtime_states() {
        let root = tempfile::tempdir().unwrap();
        for n in [2, 8, 11] {
            let target = root.path().join(format!("closure-{n}"));
            std::fs::create_dir(&target).unwrap();
            symlink(&target, root.path().join(format!("system-{n}-link"))).unwrap();
        }
        let profile = root.path().join("system");
        symlink(root.path().join("closure-11"), &profile).unwrap();
        let states = || {
            enumerate(
                &profile,
                &root.path().join("closure-2"),
                &root.path().join("closure-8"),
            )
            .unwrap()
        };
        let result = states();
        assert_eq!(
            result.iter().map(|g| g.id).collect::<Vec<_>>(),
            vec![11, 8, 2]
        );
        assert!(result[0].next_boot && result[1].booted && result[2].active);
        symlink(
            root.path().join("closure-2"),
            root.path().join("system-20-link"),
        )
        .unwrap();
        let active: Vec<_> = states().iter().filter(|g| g.active).map(|g| g.id).collect();
        assert_eq!(active, vec![20]);
    }
}
