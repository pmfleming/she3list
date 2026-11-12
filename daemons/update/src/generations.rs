//! Retained NixOS systems, with immutable inventories and optional old evidence.
use crate::{config::Config, fs, process::Runner, source::Source};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use shelllist_update_status::generations::{Generation, Query};
use std::{
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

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
        let name = entry.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|s| s.strip_prefix(&prefix))
            .and_then(|s| s.strip_suffix("-link"))
            .and_then(|s| s.parse::<u64>().ok())
        else {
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
    let profile_id = std::fs::read_link(profile).ok().and_then(|p| {
        p.file_name()?
            .to_str()?
            .strip_prefix(&prefix)?
            .strip_suffix("-link")?
            .parse::<u64>()
            .ok()
    });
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

fn document(system: &Path, relative: &str) -> Result<Value> {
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
fn package_matches(p: &Value, needle: &str) -> bool {
    ["name", "version", "package_id"].iter().any(|key| {
        p[*key]
            .as_str()
            .unwrap_or("")
            .to_lowercase()
            .contains(needle)
    })
}
fn local_package(p: &Value) -> bool {
    p["kind"] == "local-helper" || p["local_repo"].is_string()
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
    let user = nix::unistd::User::from_name(&config.username).ok()??;
    Some(user.dir.join("Projects").join(repo))
}
async fn local_comparison(
    config: &Config,
    runner: &Runner,
    package: &Value,
    recorded: &Value,
) -> Value {
    let Some(repo) = repo_for(config, package) else {
        return json!({"available":false,"reason":"Repository mapping not recorded"});
    };
    let source = Source { config, runner };
    let read = async {
        let revision = source.revision(&repo).await?;
        let names = source
            .git_at(&repo, &["ls-files", "--cached", "-z"])
            .await?;
        let live = crate::manifest::identities(&repo, &names)?;
        let hash = fs::hash(&serde_json::to_vec(&live)?);
        let installed = &recorded["sources"][repo.to_string_lossy().as_ref()];
        let unchanged = installed
            .as_object()
            .map(|_| fs::hash(&serde_json::to_vec(installed).unwrap_or_default()) == hash);
        let dirty = !source
            .git_at(&repo, &["status", "--porcelain=v1", "--untracked-files=no"])
            .await?
            .is_empty();
        // Package version declarations are evidence, never a freshness shortcut.
        let version = text(&repo, "Cargo.toml").and_then(|s| {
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
        let version = version.or_else(|| {
            document(&repo, "package.json")
                .ok()
                .and_then(|p| p["version"].as_str().map(str::to_owned))
        });
        Ok::<_, anyhow::Error>(
            json!({"available":true,"repository":repo,"version":version,"revision":revision,"dirty":dirty,"source_hash":hash,"unchanged":unchanged}),
        )
    };
    read.await
        .unwrap_or_else(|e| json!({"available":false,"repository":repo,"error":e.to_string()}))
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
        let needle = query.query.to_lowercase();
        let items: Vec<Value> = generations
            .iter()
            .skip(query.offset)
            .take(50)
            .map(|g| {
                let mut value = serde_json::to_value(g).expect("serializable generation");
                value["matches"] = if needle.is_empty() {
                    Value::Null
                } else if query.page == "libraries" {
                    fs::read_json::<Value>(
                        &config
                            .state_directory
                            .join("generations")
                            .join(format!("{}.json", fs::hash(g.system.as_bytes()))),
                    )
                    .ok()
                    .flatten()
                    .and_then(|v| {
                        v["dependencies"].as_array().map(|ps| {
                            ps.iter()
                                .filter(|p| {
                                    p["store_path"]
                                        .as_str()
                                        .unwrap_or("")
                                        .to_lowercase()
                                        .contains(&needle)
                                })
                                .count()
                        })
                    })
                    .map_or(Value::Null, |count| json!(count))
                } else {
                    document(
                        Path::new(&g.system),
                        "etc/shelllist/application-inventory.json",
                    )
                    .ok()
                    .and_then(|v| {
                        v["packages"].as_array().map(|ps| {
                            ps.iter()
                                .filter(|p| {
                                    package_matches(p, &needle)
                                        && match query.page.as_str() {
                                            "local" => local_package(p),
                                            "applications" => !local_package(p),
                                            _ => true,
                                        }
                                })
                                .count()
                        })
                    })
                    .map_or(Value::Null, |count| json!(count))
                };
                value
            })
            .collect();
        return Ok(
            json!({"revision":revision,"items":items,"total":generations.len(),"next_offset":(query.offset+50<generations.len()).then_some(query.offset+50)}),
        );
    };
    let generation = generations
        .iter()
        .find(|g| g.id == id)
        .context("generation is no longer retained")?;
    let system = Path::new(&generation.system);
    let inventory = document(system, "etc/shelllist/application-inventory.json");
    let packages = inventory
        .as_ref()
        .ok()
        .and_then(|v| v["packages"].as_array());
    let mut result = json!({"revision":revision,"generation":generation,"page":query.page,"items":[],"total":0,"next_offset":null});
    match query.page.as_str() {
        "system" => {
            let kernel = std::fs::read_dir(system.join("kernel-modules/lib/modules"))
                .ok()
                .and_then(|mut d| d.next())
                .and_then(|r| r.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned());
            result["items"] = json!([
                {"name":"NixOS","version":text(system,"nixos-version")},
                {"name":"Linux","version":kernel,"package":"linux"},
                {"name":"Hyprland","version":packages.and_then(|ps| ps.iter().find(|p| p["name"] == "hyprland")).and_then(|p| p["version"].as_str()),"package":"hyprland"},
                {"name":"System path","version":generation.system}
            ]);
        }
        "local" | "applications" => {
            let Some(packages) = packages else {
                result["error"] = json!("Inventory not recorded");
                return Ok(result);
            };
            let q = query.query.to_lowercase();
            let filtered: Vec<_> = packages
                .iter()
                .filter(|p| {
                    local_package(p) == (query.page == "local")
                        && (q.is_empty() || package_matches(p, &q))
                })
                .collect();
            result["total"] = json!(filtered.len());
            result["next_offset"] =
                json!((query.offset + 100 < filtered.len()).then_some(query.offset + 100));
            let mut items: Vec<Value> = filtered
                .into_iter()
                .skip(query.offset)
                .take(100)
                .cloned()
                .collect();
            if generation.active && query.page == "local" {
                let recorded =
                    document(system, "etc/shelllist/local-sources.json").unwrap_or(Value::Null);
                let mut runner = Runner::new(config.runtime_path.as_str());
                runner.timeout = std::time::Duration::from_secs(2);
                for item in &mut items {
                    item["comparison"] = local_comparison(config, &runner, item, &recorded).await;
                }
            }
            result["items"] = json!(items);
        }
        "libraries" => {
            let record = fs::read_json::<Value>(
                &config
                    .state_directory
                    .join("generations")
                    .join(format!("{}.json", fs::hash(generation.system.as_bytes()))),
            )?;
            let Some(record) = record else {
                result["error"] = json!("Dependency inventory not recorded");
                return Ok(result);
            };
            let dependencies = record["dependencies"]
                .as_array()
                .context("Dependency inventory not recorded")?;
            let q = query.query.to_lowercase();
            let filtered: Vec<_> = dependencies
                .iter()
                .filter(|v| {
                    q.is_empty()
                        || v["store_path"]
                            .as_str()
                            .unwrap_or("")
                            .to_lowercase()
                            .contains(&q)
                })
                .collect();
            result["total"] = json!(filtered.len());
            result["next_offset"] =
                json!((query.offset + 100 < filtered.len()).then_some(query.offset + 100));
            result["items"] = json!(
                filtered
                    .into_iter()
                    .skip(query.offset)
                    .take(100)
                    .collect::<Vec<_>>()
            );
        }
        "changes" => {
            let user =
                nix::unistd::User::from_name(&config.username)?.context("source user missing")?;
            let history = user.dir.join(".local/state/nixos-rebuild/history.jsonl");
            let mut records: Vec<Value> =
                fs::read_bounded(&history, 16 * 1024 * 1024, "rebuild history too large")
                    .ok()
                    .map(|bytes| {
                        String::from_utf8_lossy(&bytes)
                            .lines()
                            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                            .filter(|r| r["system_after"] == generation.system)
                            .collect()
                    })
                    .unwrap_or_default();
            let transitions = fs::read_json::<Vec<Value>>(
                &config.state_directory.join("generations/transitions.json"),
            )
            .ok()
            .flatten()
            .unwrap_or_default();
            records.extend(
                transitions
                    .into_iter()
                    .filter(|r| r["system_after"] == generation.system),
            );
            records.sort_by_key(|r| r["started_at"].as_u64().unwrap_or(0));
            result["items"] = json!(records.iter().rev().take(20).collect::<Vec<_>>());
            if generation.active {
                result["previous_system"] = records
                    .iter()
                    .rev()
                    .find(|r| r["deployed"] == true && r["system_before"] != r["system_after"])
                    .map(|r| r["system_before"].clone())
                    .unwrap_or(Value::Null);
            }
        }
        _ => anyhow::bail!("unknown generation page"),
    }
    if generation.active && matches!(query.page.as_str(), "system" | "applications" | "changes") {
        let ledger = crate::availability::Ledger::load(&config.state_directory.join("packages"));
        result["availability"] = match ledger {
            Ok(ledger) => {
                let policies = crate::package_plan::policies(config)?.1;
                let mut projected = Vec::new();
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
                    if let crate::policy::Selection::Selected { candidate, .. } =
                        crate::policy::resolve(policy, &ledger.candidates, crate::job::now())?
                    {
                        if !projected.contains(&candidate) {
                            projected.push(candidate);
                        }
                    }
                }
                json!({"candidates":projected,"checked_at":ledger.checked_at,"errors":ledger.errors})
            }
            Err(e) => json!({"error":e.to_string()}),
        };
        result["policies"] = json!(crate::package_plan::policies(config)?.1);
        result["vendor"] = json!(crate::vendor::reports(config));
    }
    Ok(result)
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
    let directory = config.state_directory.join("generations");
    fs::private_directory(&directory)?;
    fs::write_json(
        &directory.join(format!(
            "{}.json",
            fs::hash(system.to_string_lossy().as_bytes())
        )),
        &json!({"system":system,"dependencies":dependencies}),
        0o644,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn historical_inventory_is_immutable_and_missing_evidence_is_explicit() {
        let root = tempfile::tempdir().unwrap();
        let config = crate::test_config::config(root.path());
        let current = root.path().join("current");
        let old = root.path().join("old");
        for path in [&current, &old] {
            std::fs::create_dir_all(path.join("etc/shelllist")).unwrap();
        }
        std::os::unix::fs::symlink(&current, &config.active_system).unwrap();
        std::os::unix::fs::symlink(&current, &config.system_profile).unwrap();
        std::os::unix::fs::symlink(&current, root.path().join("profile-11-link")).unwrap();
        std::os::unix::fs::symlink(&old, root.path().join("profile-2-link")).unwrap();
        std::fs::write(old.join("etc/shelllist/application-inventory.json"), br#"{"packages":[{"name":"editor","version":"1.0"},{"name":"shelllist","kind":"local-helper","version":"0.1"}]}"#).unwrap();
        let query = Query {
            generation: Some(2),
            page: "applications".into(),
            query: "editor".into(),
            ..Default::default()
        };
        let result = read(&config, query.clone()).await.unwrap();
        assert_eq!(result["items"][0]["version"], "1.0");
        assert_eq!(result["total"], 1);
        assert!(result.get("availability").is_none());
        assert!(result.get("policies").is_none());
        let missing = read(
            &config,
            Query {
                generation: Some(11),
                ..query
            },
        )
        .await
        .unwrap();
        assert_eq!(missing["error"], "Inventory not recorded");
        let local = read(
            &config,
            Query {
                generation: Some(2),
                page: "local".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(local["items"][0]["name"], "shelllist");
        assert!(local["items"][0].get("comparison").is_none());
        assert!(
            read(
                &config,
                Query {
                    generation: Some(2),
                    page: "system".into(),
                    revision: Some("stale".into()),
                    ..Default::default()
                }
            )
            .await
            .is_err()
        );
    }

    #[test]
    fn all_retained_generations_and_divergent_runtime_states() {
        let root = tempfile::tempdir().unwrap();
        for n in [2, 8, 11] {
            let target = root.path().join(format!("closure-{n}"));
            std::fs::create_dir(&target).unwrap();
            std::os::unix::fs::symlink(&target, root.path().join(format!("system-{n}-link")))
                .unwrap();
        }
        let profile = root.path().join("system");
        std::os::unix::fs::symlink(root.path().join("closure-11"), &profile).unwrap();
        let result = enumerate(
            &profile,
            &root.path().join("closure-2"),
            &root.path().join("closure-8"),
        )
        .unwrap();
        assert_eq!(
            result.iter().map(|g| g.id).collect::<Vec<_>>(),
            vec![11, 8, 2]
        );
        assert!(result[0].next_boot && result[1].booted && result[2].active);
        std::os::unix::fs::symlink(
            root.path().join("closure-2"),
            root.path().join("system-20-link"),
        )
        .unwrap();
        let duplicates = enumerate(
            &profile,
            &root.path().join("closure-2"),
            &root.path().join("closure-8"),
        )
        .unwrap();
        let active: Vec<_> = duplicates
            .iter()
            .filter(|g| g.active)
            .map(|g| g.id)
            .collect();
        assert_eq!(active, vec![20]);
        assert!(!duplicates.iter().find(|g| g.id == 2).unwrap().active);
    }
}
