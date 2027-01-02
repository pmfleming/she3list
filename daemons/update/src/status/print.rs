//! The status as a person reads it in a terminal.
use super::{brief, known};
use crate::{config::Config, fs};
use anyhow::Result;
use serde::Deserialize;
use shelllist_update_status::JobStatus;
use std::{fmt::Write, path::PathBuf};
use update_api::{
    building::BuildSettings,
    generations::JobSeen,
    observations::LaneJob,
    overview::{Baseline, Report, Timers, ToolState},
    software::ToolReport,
};

/// What the scripts of a rebuild write down about one.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Rebuild {
    outcome: Option<String>,
    finished_at: Option<u64>,
    log: Option<String>,
    error: Option<String>,
    system_after: Option<String>,
    pid: Option<u64>,
    boot_id: Option<String>,
    process_start: Option<String>,
}
impl Rebuild {
    /// What cannot be read is told in the place of what it would say.
    fn read(path: &std::path::Path) -> Self {
        let read = fs::optional_bounded_json(path, 1024 * 1024, "status record too large");
        let why = match read {
            Ok(Some(record)) => return record,
            Ok(None) => "not recorded".into(),
            Err(error) => format!("{}: {}", path.display(), brief(&error)),
        };
        Self {
            error: Some(why),
            ..Self::default()
        }
    }
    fn runs(&self) -> bool {
        let (Some(pid), Some(boot), Some(start)) = (self.pid, &self.boot_id, &self.process_start)
        else {
            return false;
        };
        crate::job::alive(pid, boot, start)
    }
}
struct Rebuilds {
    latest: Rebuild,
    deployed: Rebuild,
    /// They run, or were interrupted.
    open: Vec<Rebuild>,
}
fn rebuild_directory(config: &Config) -> Result<PathBuf> {
    let user = config.user()?;
    let state = if nix::unistd::geteuid().is_root() {
        user.dir.join(".local/state")
    } else {
        std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| user.dir.join(".local/state"))
    };
    Ok(state.join("nixos-rebuild"))
}
fn rebuilds(directory: &std::path::Path) -> Rebuilds {
    Rebuilds {
        latest: Rebuild::read(&directory.join("latest-run.json")),
        deployed: Rebuild::read(&directory.join("last-deployment.json")),
        open: std::fs::read_dir(directory)
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".run.json"))
            .map(|entry| Rebuild::read(&entry.path()))
            .collect(),
    }
}

pub async fn print(config: &Config) -> Result<()> {
    let report = super::report(config).await?;
    let rebuilds = rebuilds(&rebuild_directory(config)?);
    print!("{}", render(&report, &rebuilds, &super::jobs(config)));
    Ok(())
}

fn or_unknown(value: Option<&str>) -> &str {
    value.unwrap_or("unknown")
}
fn yes_or_no(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "true",
        Some(false) => "false",
        None => "unknown",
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
fn tool_error(tool: &ToolReport) -> Option<&str> {
    let built = || Some(tool.build_failure.as_ref()?.error.as_str());
    tool.error.as_deref().or_else(built)
}
fn job_error_summary(error: &str, tools: &[ToolState]) -> String {
    let related: Vec<_> = tools
        .iter()
        .map(|tool| &tool.report)
        .filter(|tool| {
            tool_error(tool)
                .and_then(|error| error.lines().next())
                .is_some_and(|line| !line.is_empty() && error.contains(line))
        })
        .map(|tool| tool.tool.name())
        .collect();
    if !related.is_empty() {
        return format!("See {} diagnostics above", related.join(", "));
    }
    let first = error.lines().next().unwrap_or("unknown error");
    let short: String = first.chars().take(160).collect();
    if short.len() < first.len() || error.lines().count() > 1 {
        format!("{short} … (the journal has the rest)")
    } else {
        short
    }
}
fn render_tool(output: &mut String, tool: &ToolReport, observed: u64) {
    let _ = writeln!(
        output,
        "{}: installed={} latest={} phase={}{}",
        tool.tool,
        or_unknown(tool.installed_version.as_deref()),
        or_unknown(tool.latest_version.as_deref()),
        tool.phase.as_str(),
        if tool.stale { " (stale)" } else { "" }
    );
    let failure = tool.build_failure.as_ref();
    if let Some(error) = tool_error(tool) {
        // Structured retry fields replace only the producer's suppression suffix.
        let first = error.split("\nBuild suppressed: ").next();
        detail(output, first.filter(|_| failure.is_some()).unwrap_or(error));
    }
    let Some(failure) = failure else {
        return;
    };
    let retry = failure.retry_at.map_or_else(
        || "blocked until packaging inputs change".into(),
        |at| {
            let when = if at > observed {
                "after"
            } else {
                "eligible since"
            };
            format!("{when} {}", timestamp(Some(at), observed))
        },
    );
    let _ = writeln!(
        output,
        "  Retry: {retry}; override: ai-tools retry {}",
        tool.tool
    );
}
fn render_baseline(output: &mut String, baseline: &Baseline, observed: u64) {
    let age = baseline.approved_at.and_then(|at| observed.checked_sub(at));
    let _ = writeln!(
        output,
        "Baseline: valid={} age={}",
        yes_or_no(baseline.valid),
        age.map_or("unknown".into(), duration)
    );
    for reason in baseline.error.iter().chain(&baseline.reasons) {
        detail(output, reason);
    }
}
fn render_job(output: &mut String, lane: &LaneJob, tools: &[ToolState], observed: u64) {
    let recorded = |job: &JobStatus| {
        let state = (job.status.as_str(), job.phase.as_str());
        (state, job.finished_at, job.error.clone())
    };
    let nothing = ("unknown", "unknown");
    let ((status, phase), finished, error) = match &lane.job {
        JobSeen::Recorded(job) => recorded(job),
        JobSeen::NotRecorded => (nothing, None, Some("not recorded".into())),
        JobSeen::Unreadable { why } => (nothing, None, Some(why.clone())),
    };
    let _ = writeln!(
        output,
        "Job {}: {status} / {phase} (finished {})",
        lane.lane,
        timestamp(finished, observed)
    );
    if let Some(error) = error {
        detail(output, &job_error_summary(&error, tools));
    }
}
fn builds(chosen: Option<BuildSettings>) -> &'static str {
    match chosen {
        None => "unknown",
        Some(it) if !it.in_background => "no",
        Some(it) if it.on_battery => "yes, also on battery",
        Some(_) => "yes, on mains power",
    }
}
fn render(report: &Report, rebuilds: &Rebuilds, jobs: &[LaneJob]) -> String {
    let mut output = String::new();
    let observed = report.observed_at;
    let Rebuilds {
        latest,
        deployed,
        open,
    } = rebuilds;
    let _ = writeln!(
        output,
        "Last rebuild: {} (finished {}, log {})",
        or_unknown(latest.outcome.as_deref()),
        timestamp(latest.finished_at.and_then(known), observed),
        or_unknown(latest.log.as_deref())
    );
    if let Some(error) = &latest.error {
        detail(&mut output, error);
    }
    let _ = writeln!(
        output,
        "Last deployment: {} (finished {})",
        or_unknown(deployed.system_after.as_deref()),
        timestamp(deployed.finished_at.and_then(known), observed)
    );
    render_baseline(&mut output, &report.baseline, observed);
    let _ = writeln!(
        output,
        "System: staged for next boot={}",
        yes_or_no(report.system.staged_for_next_boot)
    );
    let _ = writeln!(output, "Builds by itself: {}", builds(report.builds));
    for tool in &report.tools {
        render_tool(&mut output, &tool.report, observed);
    }
    for job in jobs {
        render_job(&mut output, job, &report.tools, observed);
    }
    for run in open {
        let state = if run.runs() { "running" } else { "interrupted" };
        let _ = writeln!(
            output,
            "Rebuild {state}: {}",
            or_unknown(run.log.as_deref())
        );
    }
    render_timers(&mut output, &report.timers, observed);
    output
}
fn render_timers(output: &mut String, timers: &Timers, observed: u64) {
    output.push_str("Timers (systemd's next scheduled times):\n");
    match timers {
        Timers::Known(timers) => {
            for timer in timers {
                let next = timer.next_at.map(|at| timestamp(Some(at), observed));
                let next = next.unwrap_or_else(|| "not scheduled".into());
                let _ = writeln!(output, "  {}: {next}", timer.unit);
            }
        }
        Timers::Unknown { why } => detail(output, why),
    }
}

#[cfg(test)]
mod tests {
    use super::{Rebuild, Rebuilds, job_error_summary, rebuilds, render, timestamp};
    use shelllist_update_status::{JobState, Lane, Phase};
    use update_api::{
        examples,
        generations::JobSeen,
        observations::LaneJob,
        overview::{Baseline, Report, Timer, Timers, ToolState},
        software::{BuildFailure, Tool, ToolPhase},
    };

    fn nothing() -> Rebuilds {
        Rebuilds {
            latest: Rebuild::default(),
            deployed: Rebuild::default(),
            open: Vec::new(),
        }
    }
    fn failed(tool: Tool, error: &str, retry_at: Option<u64>) -> ToolState {
        let mut report = examples::software().tools.remove(0);
        report.tool = tool;
        report.phase = ToolPhase::Failed;
        report.error = None;
        report.build_failure = Some(BuildFailure {
            derivation: None,
            error: error.into(),
            deterministic: retry_at.is_none(),
            first_failed_at: 1,
            last_failed_at: 1,
            attempts: 1,
            retry_at,
        });
        ToolState {
            report,
            fallbacks: None,
        }
    }
    fn job(lane: Lane, state: JobState, phase: Phase, error: &str) -> LaneJob {
        let mut job = examples::job();
        (job.status, job.phase) = (state, phase);
        (job.finished_at, job.error) = (Some(1_700_000_000), Some(error.into()));
        LaneJob {
            lane,
            job: JobSeen::Recorded(Box::new(job)),
        }
    }

    #[test]
    fn diagnostics_are_printed_once_and_times_are_readable() {
        let error = format!(
            "Cannot build '/nix/store/test.drv'.\n{}\nlast diagnostic line",
            "build details\n".repeat(100)
        );
        let aggregate = format!("t3: {error}");
        let mut tool = failed(Tool::T3, &error, Some(1_700_001_800));
        tool.report.error = Some(format!(
            "{error}\nBuild suppressed: retry after 1700001800; use ai-tools retry t3"
        ));
        let report = Report {
            observed_at: 1_700_000_000,
            baseline: Baseline {
                valid: Some(false),
                approved_at: Some(1_700_000_000 - 90_000),
                reasons: vec!["configuration changed".into()],
                ..Baseline::default()
            },
            tools: vec![tool],
            timers: Timers::Known(vec![
                Timer {
                    unit: "updates.timer".into(),
                    next_at: Some(1_700_000_060),
                    last_at: None,
                },
                Timer {
                    unit: "disabled.timer".into(),
                    next_at: None,
                    last_at: None,
                },
            ]),
            ..examples::report()
        };
        let mut rebuilds = nothing();
        rebuilds.latest = Rebuild {
            outcome: Some("FAILED".into()),
            finished_at: Some(1_699_996_400),
            log: Some("/tmp/build.log".into()),
            ..Rebuild::default()
        };
        let problem = "unique job problem\nextra detail";
        let jobs = [
            job(Lane::System, JobState::Failed, Phase::Checking, problem),
            job(Lane::AiTools, JobState::Failed, Phase::Blocked, &aggregate),
            job(
                Lane::AiToolsStale,
                JobState::Completed,
                Phase::Stale,
                &aggregate,
            ),
        ];
        let output = render(&report, &rebuilds, &jobs);
        assert_eq!(output.matches("last diagnostic line").count(), 1);
        for expected in [
            "\n  build details\n",
            "Job ai-tools: failed / blocked",
            "See t3 diagnostics above",
            "unique job problem … (the journal has the rest)",
            "2023-11-14T21:13:20Z (1h ago)",
            "Retry: after 2023-11-14T22:43:20Z (in 30m)",
            "age=1d 1h",
            "2023-11-14T22:14:20Z (in 1m)",
            "disabled.timer: not scheduled",
            "  configuration changed\n",
        ] {
            assert!(output.contains(expected), "{expected}\n{output}");
        }
        assert!(!output.contains("1700001800") && !output.contains("\\n"));
    }

    #[test]
    fn unknown_invalid_and_overdue_times_are_told_as_such() {
        assert_eq!(timestamp(None, 10), "unknown");
        assert_eq!(timestamp(Some(u64::MAX), 10), "unknown (invalid timestamp)");
        assert_eq!(timestamp(Some(0), 60), "1970-01-01T00:00:00Z (1m ago)");
        let report = Report {
            observed_at: 60,
            tools: vec![
                failed(Tool::T3, "broken", Some(0)),
                failed(Tool::Pi, "broken", None),
            ],
            ..examples::report()
        };
        let output = render(&report, &nothing(), &[]);
        for expected in [
            "Last deployment: unknown (finished unknown)",
            "Retry: eligible since 1970-01-01T00:00:00Z (1m ago)",
            "Retry: blocked until packaging inputs change",
        ] {
            assert!(output.contains(expected), "{expected}\n{output}");
        }
        let summary = job_error_summary(&"x".repeat(8000), &[]);
        assert!(summary.len() < 220 && summary.contains("journal"));
    }

    #[test]
    fn records_of_a_rebuild_that_are_missing_broken_or_links_are_told_and_never_followed() {
        let temp = tempfile::tempdir().unwrap();
        let why = || rebuilds(temp.path()).latest.error;
        assert_eq!(why().as_deref(), Some("not recorded"));
        let path = temp.path().join("latest-run.json");
        for broken in ["invalid", "7"] {
            std::fs::write(&path, broken).unwrap();
            assert!(why().unwrap().contains("latest-run.json"), "{broken}");
        }
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", &path).unwrap();
        assert!(why().unwrap().contains("latest-run.json"));
        std::fs::write(
            temp.path().join("one.run.json"),
            format!(r#"{{"pid":{},"boot_id":"old"}}"#, std::process::id()),
        )
        .unwrap();
        let open = rebuilds(temp.path()).open;
        assert_eq!(open.len(), 1);
        assert!(!open[0].runs(), "it is from another start of the computer");
    }
}
