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
            .then(|| fs::hash(installed.to_string().as_bytes()) == hash);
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
    json!({"revision":revision,"items":items,"total":generations.len(),
        "next_offset":(next < generations.len()).then_some(next)})
}

pub async fn read(config: &Config, query: Query) -> Result<Value> {
    ensure!(
        query.offset <= 10000 && query.query.len() <= 200,
        "generation query exceeds bounds"
    );
    let generations = enumerate(
        &config.system_profile,
        &config.active_system,
        Path::new("/run/booted-system"),
    )?;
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
    let system = Path::new(&generation.system);
    let packages = packages(system);
    let needle = query.query.to_lowercase();
    match query.page.as_str() {
        "system" => {
            let kernel = std::fs::read_dir(system.join("kernel-modules/lib/modules"))
                .ok()
                .and_then(|mut d| d.next())
                .and_then(|r| r.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned());
            let hyprland = packages
                .iter()
                .flatten()
                .find(|p| p["name"] == "hyprland")
                .and_then(|p| p["version"].as_str());
            result["items"] = json!([
                {"name":"NixOS","version":text(system,"nixos-version")},
                {"name":"Linux","version":kernel,"package":"linux"},
                {"name":"Hyprland","version":hyprland,"package":"hyprland"},
                {"name":"System path","version":generation.system}
            ]);
        }
        "local" | "applications" => {
            let Some(packages) = packages else {
                result["error"] = json!("Inventory not recorded");
                return Ok(result);
            };
            let filtered = packages
                .into_iter()
                .filter(|p| on_page(&query.page, p) && package_matches(p, &needle))
                .collect();
            let mut items = paginate(&mut result, filtered, query.offset);
            if generation.active && query.page == "local" {
                let recorded =
                    document(system, "etc/shelllist/local-sources.json").unwrap_or(Value::Null);
                let mut runner = config.runner();
                runner.timeout = std::time::Duration::from_secs(2);
                let repos: BTreeSet<PathBuf> =
                    items.iter().filter_map(|p| repo_for(config, p)).collect();
                let compared: BTreeMap<PathBuf, Value> =
                    futures_util::future::join_all(repos.into_iter().map(|repo| {
                        let (runner, recorded) = (&runner, &recorded);
                        async move {
                            let comparison =
                                local_comparison(config, runner, &repo, recorded).await;
                            (repo, comparison)
                        }
                    }))
                    .await
                    .into_iter()
                    .collect();
                for item in &mut items {
                    item["comparison"] = match repo_for(config, item) {
                        Some(repo) => compared[&repo].clone(),
                        None => {
                            json!({"available":false,"reason":"Repository mapping not recorded"})
                        }
                    };
                }
            }
            result["items"] = json!(items);
        }
        "libraries" => {
            let Some(dependencies) = dependencies(config, &generation.system)? else {
                result["error"] = json!("Dependency inventory not recorded");
                return Ok(result);
            };
            let filtered = dependencies
                .into_iter()
                .filter(|v| contains(&v["store_path"], &needle))
                .collect();
            result["items"] = json!(paginate(&mut result, filtered, query.offset));
        }
        "changes" => changes(config, generation, &mut result)?,
        _ => bail!("unknown generation page"),
    }
    if generation.active && query.page != "local" && query.page != "libraries" {
        let policies = crate::package_plan::policies(config)?.1;
        result["availability"] =
            availability(config, &policies).unwrap_or_else(|e| json!({"error":e.to_string()}));
        result["policies"] = json!(policies);
        result["vendor"] = json!(crate::vendor::reports(config));
    }
    Ok(result)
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
    use super::{dependency_path, enumerate, read};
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
