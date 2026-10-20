//! Display only. Reading status never acquires mutation locks or authorizes work.
use crate::{
    config::Config, fs, job::now, process::Runner, source::Source, transaction::Approval, vendor,
};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::Duration,
};

fn optional_json(path: &Path) -> Result<Option<Value>> {
    if fs::optional_metadata(path)?.is_none() {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    fs::open_regular(path)?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() <= 1024 * 1024, "status record too large");
    let value: Value = serde_json::from_slice(&bytes)?;
    anyhow::ensure!(value.is_object(), "status record must be an object");
    Ok(Some(value))
}
fn display_file(path: &Path) -> Value {
    match optional_json(path) {
        Ok(Some(value)) => value,
        Ok(None) => json!({"available":false,"reason":"not recorded"}),
        Err(error) => json!({"available":false,"error":format!("{}: {error:#}",path.display())}),
    }
}
fn latest_rebuild(directory: &Path) -> Value {
    let record = display_file(&directory.join("latest-run.json"));
    if record.get("reason").and_then(Value::as_str) != Some("not recorded") {
        return record;
    }
    let legacy = || -> Result<Value> {
        let path = std::fs::canonicalize(directory.join("latest.log"))?;
        anyhow::ensure!(
            path.parent() == Some(std::fs::canonicalize(directory)?.as_path()),
            "legacy log escapes rebuild directory"
        );
        let mut file = fs::open_regular(&path)?;
        let metadata = file.metadata()?;
        file.seek(SeekFrom::Start(metadata.len().saturating_sub(32768)))?;
        let mut bytes = Vec::new();
        file.take(32768).read_to_end(&mut bytes)?;
        let text = String::from_utf8_lossy(&bytes);
        let outcome = text
            .lines()
            .rev()
            .find_map(|line| {
                line.strip_prefix("=== REBUILD ")
                    .and_then(|s| s.split_once(" ("))
                    .map(|(outcome, _)| outcome)
            })
            .unwrap_or("UNKNOWN (legacy run has no terminal summary)");
        Ok(
            json!({"legacy":true,"outcome":outcome,"log":path,"finished_at":metadata.modified()?.duration_since(std::time::UNIX_EPOCH)?.as_secs(),"timestamp_source":"log mtime"}),
        )
    };
    legacy().unwrap_or_else(|error| json!({"available":false,"reason":format!("no readable rebuild record: {error:#}")}))
}
fn pointer(path: &Path) -> Value {
    match std::fs::canonicalize(path) {
        Ok(path) => json!(path),
        Err(error) => json!({"error":format!("{}: {error}",path.display())}),
    }
}
async fn baseline(config: &Config, runner: &Runner) -> Result<Value> {
    let Some(value) = optional_json(&config.state_directory.join("approval.json"))? else {
        return Ok(json!({"valid":false,"reason":"no approved baseline","age_seconds":null}));
    };
    let approval: Approval = serde_json::from_value(value)?;
    let source = Source { config, runner };
    let mut reasons = Vec::new();
    if std::fs::canonicalize(&config.active_system)? != approval.system {
        reasons.push("active system differs from approval".to_owned());
    }
    if !source.clean_except_lock().await? {
        reasons.push("configuration has unapproved edits".into());
    }
    let names = source.git(&["ls-files", "--cached", "-z"]).await?;
    let identity = crate::manifest::identities(&config.flake_directory, &names)?;
    if fs::hash(&serde_json::to_vec(&identity)?) != approval.source_hash {
        reasons.push("configuration content/type/mode differs from approval".into());
    }
    if fs::file_hash(&config.flake_directory.join("flake.lock"))? != approval.lock_hash {
        reasons.push("flake.lock differs from approval".into());
    }
    // Match the updater's lock-only-commit rule without rewriting approval.
    let revision = source.revision(&config.flake_directory).await?;
    if revision != approval.revision
        && fs::hash(
            &source
                .git(&["show", &format!("{revision}:flake.lock")])
                .await?,
        ) != approval.lock_hash
    {
        reasons.push("new revision does not commit the approved lock".into());
    }
    Ok(
        json!({"valid":reasons.is_empty(),"reasons":reasons,"approval":approval,
        "age_seconds":approval.approved_at.and_then(|at| now().checked_sub(at))}),
    )
}
fn rebuild_directory(config: &Config) -> Result<PathBuf> {
    let user = nix::unistd::User::from_name(&config.username)?.context("source user missing")?;
    let state = if nix::unistd::geteuid().is_root() {
        user.dir.join(".local/state")
    } else {
        std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| user.dir.join(".local/state"))
    };
    Ok(state.join("nixos-rebuild"))
}
pub async fn report(config: &Config) -> Result<Value> {
    let mut runner = Runner::new(config.runtime_path.as_str());
    runner.timeout = Duration::from_secs(15);
    let rebuild = rebuild_directory(config)?;
    let baseline = baseline(config, &runner)
        .await
        .unwrap_or_else(|error| json!({"valid":null,"error":format!("{error:#}")}));
    let active = pointer(&config.active_system);
    let profile = pointer(&config.system_profile);
    let boot = pointer(Path::new("/run/booted-system"));
    let pending_transaction =
        fs::optional_metadata(&config.state_directory.join("transaction.json"))?.is_some();
    let approved_system = &baseline["approval"]["system"];
    let staged = if pending_transaction || !active.is_string() || !profile.is_string() {
        Value::Null
    } else if active == profile {
        json!(false)
    } else if approved_system == &profile {
        json!(true)
    } else {
        Value::Null // A profile pointer alone does not prove boot staging completed.
    };
    let timers = runner
        .run(
            "systemctl",
            &[
                "list-timers",
                "--all",
                "--no-pager",
                "--output=json",
                "nixos-ai-tools-*.timer",
                "nixos-update-*.timer",
            ],
        )
        .await
        .and_then(|bytes| Ok(serde_json::from_slice::<Value>(&bytes)?))
        .unwrap_or_else(|error| json!({"error":format!("timer status unavailable: {error:#}")}));
    let mut jobs: serde_json::Map<String, Value> = ["system", "ai-tools", "ai-tools-stale"]
        .into_iter()
        .map(|name| {
            let mut value = display_file(
                &config
                    .state_directory
                    .join("jobs")
                    .join(format!("{name}.json")),
            );
            if value.get("available").is_none() && shelllist_update_status::JobStatus::decode(&serde_json::to_vec(&value).unwrap_or_default()).is_err() {
                value = json!({"available":false,"status":"failed","error":"invalid or unsupported worker status"});
            }
            if value["status"] == "running" && !process_alive(&value) {
                value["status"] = json!("interrupted");
                value["error"] = json!("worker exited without a terminal status");
            }
            (name.into(), value)
        })
        .collect();
    reconcile_stale(&mut jobs);
    let running: Vec<_> = std::fs::read_dir(&rebuild)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".run.json"))
        .map(|entry| {
            let mut value = display_file(&entry.path());
            value["status"] = json!(if process_alive(&value) {
                "running"
            } else {
                "interrupted"
            });
            value
        })
        .collect();
    Ok(
        json!({"schema_version":1,"observed_at":now(),"baseline":baseline,
        "rebuild":{"latest":latest_rebuild(&rebuild),"last_deployment":display_file(&rebuild.join("last-deployment.json")),"running_or_abandoned":running},
        "system":{"active":active,"booted":boot,"profile":profile,"staged_for_next_boot":staged,"pending_transaction":pending_transaction,
            "readiness":display_file(&config.state_directory.join("delayed/readiness.json")),
            "queued":fs::optional_metadata(&config.state_directory.join("delayed/queue.json"))?.is_some()},
        "jobs":jobs,"tools":vendor::reports(config),"timers":timers}),
    )
}
fn reconcile_stale(jobs: &mut serde_json::Map<String, Value>) {
    let superseded = jobs
        .get("ai-tools")
        .zip(jobs.get("ai-tools-stale"))
        .and_then(|(update, stale)| {
            shelllist_update_status::stale_superseded_at(
                update["status"].as_str().unwrap_or_default(),
                update["phase"].as_str().unwrap_or_default(),
                update["finished_at"].as_u64(),
                stale["phase"].as_str().unwrap_or_default(),
                stale["finished_at"].as_u64(),
            )
        });
    if let Some(at) = superseded
        && let Some(stale) = jobs.get_mut("ai-tools-stale")
    {
        stale["phase"] = json!("current");
        stale["error"] = Value::Null;
        stale["superseded_by"] = json!(at);
    }
}
fn process_alive(value: &Value) -> bool {
    let Some(pid) = value["pid"].as_u64() else {
        return false;
    };
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap_or_default();
    if value["boot_id"].as_str() != Some(boot.trim()) {
        return false;
    }
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .is_some_and(|stat| {
            let Some((_, fields)) = stat.rsplit_once(')') else {
                return false;
            };
            let fields: Vec<_> = fields.split_whitespace().collect();
            !matches!(fields.first(), Some(&"Z" | &"X"))
                && value["process_start"].as_str() == fields.get(19).copied()
        })
}
pub async fn print(config: &Config, json_output: bool) -> Result<()> {
    let value = report(config).await?;
    if json_output {
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    let latest = &value["rebuild"]["latest"];
    let text = |value: &Value| {
        value.as_str().map(str::to_owned).unwrap_or_else(|| {
            if value.is_null() {
                "unknown".into()
            } else {
                value.to_string()
            }
        })
    };
    println!(
        "Last rebuild: {} (finished {}, log {})",
        text(&latest["outcome"]),
        text(&latest["finished_at"]),
        text(&latest["log"])
    );
    let deployed = &value["rebuild"]["last_deployment"];
    println!(
        "Last deployment: {} (finished {})",
        text(&deployed["system_after"]),
        text(&deployed["finished_at"])
    );
    if let Some(reason) = latest.get("error").and_then(Value::as_str) {
        println!("  {reason}");
    }
    println!(
        "Baseline: valid={} age={} {}",
        text(&value["baseline"]["valid"]),
        value["baseline"]["age_seconds"]
            .as_u64()
            .map_or("unknown".into(), |seconds| format!("{seconds}s")),
        value["baseline"]
            .get("error")
            .or_else(|| value["baseline"].get("reason"))
            .unwrap_or(&value["baseline"]["reasons"])
    );
    println!(
        "System: staged for next boot={} queued={} ready={}",
        value["system"]["staged_for_next_boot"],
        value["system"]["queued"],
        value["system"]["readiness"]["ready"]
    );
    for tool in value["tools"].as_array().into_iter().flatten() {
        println!(
            "{}: installed={} latest={} phase={}{}",
            text(&tool["tool"]),
            text(&tool["installed_version"]),
            text(&tool["latest_version"]),
            text(&tool["phase"]),
            if tool["stale"] == true {
                " (stale)"
            } else {
                ""
            }
        );
        if !tool["error"].is_null() {
            println!("  {}", tool["error"].as_str().unwrap_or("unknown error"));
        }
        if tool["build_failure"].is_object() {
            println!(
                "  retry_at={} deterministic={}",
                tool["build_failure"]["retry_at"], tool["build_failure"]["deterministic"]
            );
        }
    }
    for (name, job) in value["jobs"].as_object().into_iter().flatten() {
        println!(
            "Job {name}: {} / {} {}",
            job["status"],
            job["phase"],
            job.get("error").unwrap_or(&Value::Null)
        );
    }
    for run in value["rebuild"]["running_or_abandoned"]
        .as_array()
        .into_iter()
        .flatten()
    {
        println!("Rebuild {}: {}", run["status"], run["log"]);
    }
    println!("Timers (systemd's next scheduled times):");
    if let Some(timers) = value["timers"].as_array() {
        for timer in timers {
            let next = timer["next"]
                .as_u64()
                .filter(|n| *n != u64::MAX)
                .map(|n| n / 1_000_000);
            println!(
                "  {}: {}",
                timer["unit"].as_str().unwrap_or("unknown"),
                next.map_or("not scheduled".into(), |at| format!(
                    "in {}s (Unix {at})",
                    at.saturating_sub(now())
                ))
            );
        }
    } else {
        println!("  {}", value["timers"]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_projection_clears_only_superseded_diagnostics_without_changing_history() {
        let mut jobs = json!({
            "ai-tools":{"status":"completed","phase":"activated","finished_at":20},
            "ai-tools-stale":{"status":"completed","phase":"stale","finished_at":10,"error":"old warning"}
        }).as_object().unwrap().clone();
        reconcile_stale(&mut jobs);
        assert_eq!(jobs["ai-tools-stale"]["phase"], "current");
        assert!(jobs["ai-tools-stale"]["error"].is_null());
        assert_eq!(jobs["ai-tools-stale"]["superseded_by"], 20);
        assert_eq!(jobs["ai-tools-stale"]["finished_at"], 10);
    }
    #[test]
    fn legacy_logs_are_read_as_diagnostics_not_invented_approval_timestamps() {
        let temp = tempfile::tempdir().unwrap();
        let log = temp.path().join("rebuild-test.failed.log");
        std::fs::write(
            &log,
            format!("{}\n=== REBUILD FAILED (2s) ===\n", "x".repeat(40000)),
        )
        .unwrap();
        std::os::unix::fs::symlink("rebuild-test.failed.log", temp.path().join("latest.log"))
            .unwrap();
        let report = latest_rebuild(temp.path());
        assert_eq!(report["outcome"], "FAILED");
        assert_eq!(report["legacy"], true);
        assert_eq!(report["timestamp_source"], "log mtime");
    }
    #[test]
    fn malformed_missing_and_symlinked_records_are_explicit_and_never_followed() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("record");
        assert_eq!(display_file(&path)["available"], false);
        std::fs::write(&path, "invalid").unwrap();
        assert!(display_file(&path)["error"].is_string());
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", &path).unwrap();
        assert!(display_file(&path)["error"].is_string());
        assert!(!process_alive(
            &json!({"pid":std::process::id(),"boot_id":"old"})
        ));
    }
}
