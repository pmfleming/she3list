//! Display only. Reading status never acquires mutation locks or authorizes work.
mod git;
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
    let bytes = fs::read_bounded(path, 1024 * 1024, "status record too large")?;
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
    // The desktop's outer read deadline is five seconds. Retire this future
    // first so Runner can drop/kill its separately owned subprocess groups,
    // rather than requiring the desktop to kill a worker with live children.
    tokio::time::timeout(Duration::from_secs(4), report_inner(config))
        .await
        .context("Update status report timed out")?
}
async fn report_inner(config: &Config) -> Result<Value> {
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
    let staged_since = if staged == true {
        baseline["approval"]["approved_at"].clone()
    } else {
        Value::Null
    };
    // Written only after a successful check, independently of a later apply.
    let last_successful_check =
        match crate::job::timestamp(&config.state_directory.join("delayed/last-check")) {
            Ok(0) => Value::Null,
            Ok(at) => json!(at),
            Err(error) => json!({"error": format!("last successful check unavailable: {error:#}")}),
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
    let jobs = jobs(&config.state_directory.join("jobs"));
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
        "system":{"active":active,"booted":boot,"profile":profile,"staged_for_next_boot":staged,"staged_since":staged_since,
            "last_successful_check":last_successful_check,"pending_transaction":pending_transaction,
            "readiness":display_file(&config.state_directory.join("delayed/readiness.json")),
            "queued":fs::optional_metadata(&config.state_directory.join("delayed/queue.json"))?.is_some()},
        "jobs":jobs,"tools":vendor::reports(config),"timers":timers,
        "git":git::report(config, &runner).await,"applications":crate::application_releases::report(config)}),
    )
}
fn jobs(directory: &Path) -> serde_json::Map<String, Value> {
    // Read the namespace once, so lanes share one snapshot and one database open.
    let cached = cached_jobs(directory);
    let mut jobs = ["system", "ai-tools", "ai-tools-stale"]
        .into_iter()
        .map(|name| {
            let value = match &cached {
                Ok(Some(rows)) => rows.iter().find(|(key, _)| key == name)
                    .map_or_else(|| json!({"available":false,"reason":"not recorded"}),
                        |(_, payload)| serde_json::from_str(payload).unwrap_or_else(|error| json!({"available":false,"error":format!("Update storage unavailable: {error}")}))),
                Ok(None) => display_file(&directory.join(format!("{name}.json"))),
                Err(error) => json!({"available":false,"error":format!("Update storage unavailable: {error:#}")}),
            };
            (name.into(), project_job(value))
        })
        .collect();
    reconcile_stale(&mut jobs);
    jobs
}
fn cached_jobs(directory: &Path) -> Result<Option<Vec<(String, String)>>> {
    let Some(state) = directory.parent() else {
        return Ok(None);
    };
    let database = state.join(shelllist_update_store::FILE_NAME);
    if fs::optional_metadata(&database)?.is_none() {
        return Ok(None);
    }
    let store = shelllist_update_store::Store::open(&database, false, true)?;
    if store.has_namespace("jobs")? {
        Ok(Some(store.observations("jobs")?))
    } else {
        Ok(None)
    }
}
fn project_job(mut value: Value) -> Value {
    if value.get("available").is_none()
        && shelllist_update_status::JobStatus::decode(
            &serde_json::to_vec(&value).unwrap_or_default(),
        )
        .is_err()
    {
        return json!({"available":false,"status":"failed","error":"invalid or unsupported worker status"});
    }
    if value["status"] == "running" && !process_alive(&value) {
        value["status"] = json!("interrupted");
        value["error"] = json!("worker exited without a terminal status");
    }
    value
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
    match (
        value["pid"].as_u64(),
        value["boot_id"].as_str(),
        value["process_start"].as_str(),
    ) {
        (Some(pid), Some(boot), Some(start)) => crate::job::alive(pid, boot, start),
        _ => false,
    }
}
pub async fn print(config: &Config, json_output: bool) -> Result<()> {
    let value = report(config).await?;
    if json_output {
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    print!("{}", render(&value));
    Ok(())
}

fn text(value: &Value) -> &str {
    match value {
        Value::String(value) => value,
        Value::Bool(true) => "true",
        Value::Bool(false) => "false",
        _ => "unknown",
    }
}
fn duration(seconds: u64) -> String {
    let (whole, rest, unit, smaller) = if seconds >= 86400 {
        (seconds / 86400, seconds % 86400 / 3600, "d", "h")
    } else if seconds >= 3600 {
        (seconds / 3600, seconds % 3600 / 60, "h", "m")
    } else if seconds >= 60 {
        (seconds / 60, seconds % 60, "m", "s")
    } else {
        return format!("{seconds}s");
    };
    if rest == 0 {
        format!("{whole}{unit}")
    } else {
        format!("{whole}{unit} {rest}{smaller}")
    }
}
fn timestamp(at: Option<u64>, observed: u64) -> String {
    let Some(at) = at else {
        return "unknown".into();
    };
    let Some(date) = i64::try_from(at)
        .ok()
        .and_then(|at| chrono::DateTime::from_timestamp(at, 0))
    else {
        return "unknown (invalid timestamp)".into();
    };
    let relative = if at > observed {
        format!("in {}", duration(at - observed))
    } else {
        format!("{} ago", duration(observed - at))
    };
    format!(
        "{} ({relative})",
        date.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    )
}
fn detail(output: &mut String, message: &str) {
    for line in message.lines() {
        output.extend(["  ", line, "\n"]);
    }
}
fn tool_error(tool: &Value) -> Option<&str> {
    tool["error"]
        .as_str()
        .or_else(|| tool["build_failure"]["error"].as_str())
}
fn job_error_summary(error: &str, tools: &[Value]) -> String {
    let related: Vec<_> = tools
        .iter()
        .filter(|tool| {
            tool_error(tool)
                .and_then(|error| error.lines().next())
                .is_some_and(|line| !line.is_empty() && error.contains(line))
        })
        .filter_map(|tool| tool["tool"].as_str())
        .collect();
    if !related.is_empty() {
        return format!(
            "See {} diagnostics above (full job error: --json)",
            related.join(", ")
        );
    }
    let first = error.lines().next().unwrap_or("unknown error");
    let short: String = first.chars().take(160).collect();
    if short.len() < first.len() || error.lines().count() > 1 {
        format!("{short} … (full diagnostics: --json)")
    } else {
        short
    }
}
fn render_tool(output: &mut String, tool: &Value, observed: u64) {
    let name = text(&tool["tool"]);
    output.push_str(&format!(
        "{name}: installed={} latest={} phase={}{}\n",
        text(&tool["installed_version"]),
        text(&tool["latest_version"]),
        text(&tool["phase"]),
        if tool["stale"] == true {
            " (stale)"
        } else {
            ""
        }
    ));
    let failure = &tool["build_failure"];
    if let Some(error) = tool_error(tool) {
        // Structured retry fields replace only the producer's suppression suffix.
        detail(
            output,
            if failure.is_object() {
                error.split("\nBuild suppressed: ").next().unwrap_or(error)
            } else {
                error
            },
        );
    }
    if !failure.is_object() {
        return;
    }
    let retry = failure["retry_at"].as_u64().map_or_else(
        || "blocked until packaging inputs change".into(),
        |at| {
            format!(
                "{} {}",
                if at > observed {
                    "after"
                } else {
                    "eligible since"
                },
                timestamp(Some(at), observed)
            )
        },
    );
    output.push_str(&format!(
        "  Retry: {retry}; override: ai-tools retry {name}\n"
    ));
}
fn render(value: &Value) -> String {
    let mut output = String::new();
    let observed = value["observed_at"].as_u64().unwrap_or(0);
    let latest = &value["rebuild"]["latest"];
    output.push_str(&format!(
        "Last rebuild: {} (finished {}, log {})\n",
        text(&latest["outcome"]),
        timestamp(latest["finished_at"].as_u64(), observed),
        text(&latest["log"])
    ));
    if let Some(reason) = latest["error"]
        .as_str()
        .or_else(|| latest["reason"].as_str())
    {
        detail(&mut output, reason);
    }
    let deployed = &value["rebuild"]["last_deployment"];
    output.push_str(&format!(
        "Last deployment: {} (finished {})\n",
        text(&deployed["system_after"]),
        timestamp(deployed["finished_at"].as_u64(), observed)
    ));
    let baseline = &value["baseline"];
    output.push_str(&format!(
        "Baseline: valid={} age={}\n",
        text(&baseline["valid"]),
        baseline["age_seconds"]
            .as_u64()
            .map_or("unknown".into(), duration)
    ));
    if let Some(reason) = baseline["error"]
        .as_str()
        .or_else(|| baseline["reason"].as_str())
    {
        detail(&mut output, reason);
    }
    for reason in baseline["reasons"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        detail(&mut output, reason);
    }
    output.push_str(&format!(
        "System: staged for next boot={} queued={} ready={}\n",
        text(&value["system"]["staged_for_next_boot"]),
        text(&value["system"]["queued"]),
        text(&value["system"]["readiness"]["ready"])
    ));
    let tools = value["tools"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    for tool in tools {
        render_tool(&mut output, tool, observed);
    }
    for (name, job) in value["jobs"].as_object().into_iter().flatten() {
        output.push_str(&format!(
            "Job {name}: {} / {} (finished {})\n",
            text(&job["status"]),
            text(&job["phase"]),
            timestamp(job["finished_at"].as_u64(), observed)
        ));
        if let Some(error) = job["error"].as_str().or_else(|| job["reason"].as_str()) {
            detail(&mut output, &job_error_summary(error, tools));
        }
    }
    for run in value["rebuild"]["running_or_abandoned"]
        .as_array()
        .into_iter()
        .flatten()
    {
        output.push_str(&format!(
            "Rebuild {}: {}\n",
            text(&run["status"]),
            text(&run["log"])
        ));
    }
    render_timers(&mut output, &value["timers"], observed);
    output
}
fn render_timers(output: &mut String, value: &Value, observed: u64) {
    output.push_str("Timers (systemd's next scheduled times):\n");
    if let Some(timers) = value.as_array() {
        for timer in timers {
            let next = timer["next"]
                .as_u64()
                .filter(|n| *n != u64::MAX)
                .map(|n| n / 1_000_000);
            output.push_str(&format!(
                "  {}: {}\n",
                text(&timer["unit"]),
                next.map_or("not scheduled".into(), |at| timestamp(Some(at), observed))
            ));
        }
    } else {
        detail(output, value["error"].as_str().unwrap_or("unavailable"));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn batched_jobs_preserve_lane_validation_and_fail_closed_on_storage_errors() {
        let root = tempfile::tempdir().unwrap();
        let (held, mut status) = crate::job::Status::start(root.path(), &crate::job::Job::Run)
            .unwrap()
            .unwrap();
        status.finish_report(crate::job::Outcome::code(0)).unwrap();
        drop(held);
        let directory = root.path().join("jobs");
        let path = root.path().join(shelllist_update_store::FILE_NAME);
        let system = std::fs::read_to_string(directory.join("system.json")).unwrap();
        shelllist_update_store::Store::open(&path, true, true)
            .unwrap()
            .replace(
                "jobs",
                &[
                    ("system".into(), system.clone()),
                    ("ai-tools".into(), "broken".into()),
                ],
            )
            .unwrap();
        std::fs::write(directory.join("system.json"), "old projection").unwrap();
        let jobs = super::jobs(&directory);
        assert_eq!(jobs["system"]["status"], "completed");
        assert_eq!(jobs["ai-tools"]["available"], false);
        assert_eq!(jobs["ai-tools-stale"]["reason"], "not recorded");
        std::fs::write(&path, "broken").unwrap();
        assert!(
            super::jobs(&directory)
                .values()
                .all(|job| job["available"] == false)
        );
        for suffix in ["", "-wal", "-shm"] {
            let file = root
                .path()
                .join(format!("{}{suffix}", shelllist_update_store::FILE_NAME));
            if file.exists() {
                std::fs::remove_file(file).unwrap();
            }
        }
        std::fs::write(directory.join("system.json"), &system).unwrap();
        assert_eq!(super::jobs(&directory)["system"]["status"], "completed");
        assert_eq!(
            std::fs::read_to_string(directory.join("system.json")).unwrap(),
            system
        );
    }
    #[test]
    #[ignore = "manual resource audit; run alone with --ignored --nocapture"]
    fn profile_update_jobs() {
        let root = tempfile::tempdir().unwrap();
        let (held, mut status) = crate::job::Status::start(root.path(), &crate::job::Job::Run)
            .unwrap()
            .unwrap();
        status.finish_report(crate::job::Outcome::code(0)).unwrap();
        drop(held);
        let start = std::time::Instant::now();
        for _ in 0..100 {
            assert_eq!(
                super::jobs(&root.path().join("jobs"))["system"]["status"],
                "completed"
            );
        }
        println!(
            "100 three-lane job snapshots: {:.3} ms",
            start.elapsed().as_secs_f64() * 1000.0
        );
    }
    use super::{
        display_file, job_error_summary, latest_rebuild, process_alive, reconcile_stale, render,
        timestamp,
    };
    use serde_json::json;
    #[test]
    fn human_status_prints_diagnostics_once_and_formats_times_without_mutating_json() {
        let error = format!(
            "Cannot build '/nix/store/test.drv'.\n{}\nlast diagnostic line",
            "build details\n".repeat(100)
        );
        let aggregate = format!("t3: {error}");
        let value = json!({
            "observed_at":1700000000,
            "rebuild":{"latest":{"outcome":"FAILED","finished_at":1699996400,"log":"/tmp/build.log"}},
            "baseline":{"valid":false,"age_seconds":90000,"reasons":["configuration changed"]},
            "tools":[{"tool":"t3","phase":"failed","installed_version":"1.0.0","latest_version":"1.0.1",
                "error":format!("{error}\nBuild suppressed: retry after 1700001800; use ai-tools retry t3"),
                "build_failure":{"error":error,"retry_at":1700001800,"deterministic":false}}],
            "jobs":{
                "ai-tools":{"status":"failed","phase":"blocked","finished_at":1700000000,"error":aggregate},
                "ai-tools-stale":{"status":"completed","phase":"stale","error":aggregate},
                "system":{"status":"failed","phase":"checking","error":"unique job problem\nextra detail"}},
            "timers":[{"unit":"updates.timer","next":1700000060000000u64},{"unit":"disabled.timer","next":u64::MAX}]
        });
        let original = value.clone();
        let output = render(&value);
        assert_eq!(output.matches("last diagnostic line").count(), 1);
        assert!(output.contains("\n  build details\n"));
        assert!(output.contains("Job ai-tools: failed / blocked"));
        assert!(output.contains("See t3 diagnostics above"));
        assert!(output.contains("unique job problem … (full diagnostics: --json)"));
        assert!(output.contains("2023-11-14T21:13:20Z (1h ago)"));
        assert!(output.contains("Retry: after 2023-11-14T22:43:20Z (in 30m)"));
        assert!(output.contains("age=1d 1h"));
        assert!(output.contains("2023-11-14T22:14:20Z (in 1m)"));
        assert!(output.contains("disabled.timer: not scheduled"));
        assert!(!output.contains("1700001800") && !output.contains("\\n"));
        assert!(!output.contains("\"failed\"") && !output.contains("null"));
        assert_eq!(value, original);
        assert!(
            serde_json::to_string(&value)
                .unwrap()
                .contains("1700001800")
        );
    }
    #[test]
    fn human_status_handles_unknown_invalid_and_overdue_times_and_bounded_job_summaries() {
        assert_eq!(timestamp(None, 10), "unknown");
        assert_eq!(timestamp(Some(u64::MAX), 10), "unknown (invalid timestamp)");
        assert_eq!(timestamp(Some(0), 60), "1970-01-01T00:00:00Z (1m ago)");
        let value = json!({"observed_at":60,"tools":[
            {"tool":"t3","build_failure":{"retry_at":0}},
            {"tool":"pi","build_failure":{"retry_at":null,"deterministic":true}}
        ]});
        let output = render(&value);
        assert!(output.contains("Last deployment: unknown (finished unknown)"));
        assert!(output.contains("Retry: eligible since 1970-01-01T00:00:00Z (1m ago)"));
        assert!(output.contains("Retry: blocked until packaging inputs change"));
        let summary = job_error_summary(&"x".repeat(8000), &[]);
        assert!(summary.len() < 220 && summary.contains("--json"));
    }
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
