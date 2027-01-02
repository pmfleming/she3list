//! Display only. Reading status never acquires mutation locks or authorizes work.
mod git;
#[expect(
    clippy::disallowed_types,
    reason = "flake.lock is JSON, as Nix writes it"
)]
mod inputs;
mod print;
pub use print::print;

use crate::{
    config::Config, fs, job::now, process::Runner, source::Source, transaction::Approval, vendor,
};
use anyhow::{Context, Result};
use serde::Deserialize;
use shelllist_update_status::{JobState, JobStatus, Lane, Phase, stale_superseded_at};
use std::{path::Path, time::Duration};
use update_api::{
    generations::JobSeen,
    observations::LaneJob,
    overview::{Baseline, Fallback, Report, SystemState, Timer, Timers, ToolState},
    software::{Applications, ToolReport},
};

/// An error as somebody reads it, without the rest of what a program had to say.
fn brief(error: &anyhow::Error) -> String {
    format!("{error:#}").chars().take(512).collect()
}
/// A time that can be one. What is written down wrongly is unknown, and never a date.
fn known(at: u64) -> Option<u64> {
    (1..253_402_300_800).contains(&at).then_some(at)
}
fn pointer(path: &Path, errors: &mut Vec<String>) -> Option<String> {
    match std::fs::canonicalize(path) {
        Ok(path) => Some(path.to_string_lossy().into_owned()),
        Err(error) => {
            errors.push(format!("{}: {error}", path.display()));
            None
        }
    }
}
fn approval(config: &Config) -> Result<Option<Approval>> {
    let path = config.state_directory.join("approval.json");
    fs::optional_bounded_json(&path, 1024 * 1024, "status record too large")
}
async fn baseline(config: &Config, runner: &Runner, approval: &Approval) -> Result<Vec<String>> {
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
    Ok(reasons)
}
async fn baseline_state(
    config: &Config,
    runner: &Runner,
    approval: &Result<Option<Approval>>,
) -> Baseline {
    let approval = match approval {
        Ok(Some(approval)) => approval,
        Ok(None) => {
            return Baseline {
                valid: Some(false),
                reasons: vec!["no approved baseline".into()],
                ..Baseline::default()
            };
        }
        Err(error) => {
            return Baseline {
                error: Some(brief(error)),
                ..Baseline::default()
            };
        }
    };
    let (reasons, error) = match baseline(config, runner, approval).await {
        Ok(reasons) => (Some(reasons), None),
        Err(error) => (None, Some(brief(&error))),
    };
    Baseline {
        valid: reasons.as_ref().map(Vec::is_empty),
        approved_at: approval.approved_at.and_then(known),
        revision: Some(approval.revision.clone()),
        reasons: reasons.unwrap_or_default(),
        error,
    }
}

pub async fn report(config: &Config) -> Result<Report> {
    // Within the time that the caller waits. Retire this future first so Runner can
    // drop/kill its separately owned subprocess groups, rather than requiring the caller to
    // kill a worker with live children.
    tokio::time::timeout(Duration::from_secs(3), report_inner(config))
        .await
        .context("Update status report timed out")?
}
async fn report_inner(config: &Config) -> Result<Report> {
    let mut runner = config.runner();
    runner.timeout = Duration::from_secs(15);
    let approval = approval(config);
    let baseline = baseline_state(config, &runner, &approval).await;
    let applications = crate::application_releases::report(config);
    let builds = crate::building::chosen(config)
        .inspect_err(|error| eprintln!("When to build cannot be read: {error:#}"))
        .ok();
    // It is read again and again, so the journal hears of it only where something is decided.
    let (supply, _) = crate::building::supply(config, &runner).await;
    Ok(Report {
        observed_at: now(),
        system: system(config, approval.ok().flatten().as_ref())?,
        baseline,
        inputs: inputs::report(config),
        tools: vendor::tool_reports(config)
            .into_iter()
            .map(|report| tool(report, &applications))
            .collect(),
        timers: timers(&runner).await,
        repository: git::report(config, &runner).await,
        configuration: config.flake_directory.to_string_lossy().into_owned(),
        applications,
        builds,
        power: supply.power(),
        battery: supply.battery(),
    })
}
fn system(config: &Config, approval: Option<&Approval>) -> Result<SystemState> {
    let mut errors = Vec::new();
    let active = pointer(&config.active_system, &mut errors);
    let booted = pointer(&config.booted_system, &mut errors);
    let profile = pointer(&config.system_profile, &mut errors);
    let pending_transaction = crate::update::recovery_pending(config).unwrap_or_else(|error| {
        errors.push(brief(&error));
        true
    });
    let approved = approval.map(|it| it.system.to_string_lossy());
    let staged = staged(
        pending_transaction,
        active.as_deref(),
        profile.as_deref(),
        approved.as_deref(),
    );
    // Written only after a successful check, independently of a later apply.
    let last_successful_check = crate::job::timestamp(
        &config.state_directory.join("delayed/last-check"),
    )
    .unwrap_or_else(|error| {
        errors.push(format!(
            "last successful check unavailable: {}",
            brief(&error)
        ));
        0
    });
    Ok(SystemState {
        staged_for_next_boot: staged,
        staged_since: approval
            .filter(|_| staged == Some(true))
            .and_then(|it| known(it.approved_at?)),
        active,
        booted,
        profile,
        pending_transaction,
        last_successful_check: known(last_successful_check),
        errors,
    })
}
/// Whether the next boot is the approved system; unknown unless proven.
fn staged(
    pending_transaction: bool,
    active: Option<&str>,
    profile: Option<&str>,
    approved: Option<&str>,
) -> Option<bool> {
    let (active, profile) = (active?, profile?);
    if pending_transaction {
        None
    } else if active == profile {
        Some(false)
    } else {
        // A profile pointer alone does not prove boot staging completed.
        (approved == Some(profile)).then_some(true)
    }
}
/// The tool's own profile and the package of the system can both be installed. The version of
/// one is never told as the version of the other.
fn tool(report: ToolReport, applications: &Applications) -> ToolState {
    let fallbacks = match applications {
        Applications::Known(inventory) => Some(
            inventory
                .packages
                .iter()
                .map(|installed| &installed.package)
                .filter(|package| package.vendor_tool.as_deref() == Some(report.tool.name()))
                .map(|package| Fallback {
                    scope: package.scope.clone(),
                    version: package.version.clone(),
                })
                .collect(),
        ),
        Applications::Unknown { .. } => None,
    };
    ToolState { report, fallbacks }
}

/// One line of `systemctl list-timers`. The times are in microseconds, and the largest number
/// there is stands for none.
#[derive(Deserialize)]
struct ListedTimer {
    unit: String,
    next: Option<u64>,
    last: Option<u64>,
}
impl From<ListedTimer> for Timer {
    fn from(timer: ListedTimer) -> Self {
        let seconds = |micros: Option<u64>| known(micros? / 1_000_000);
        Self {
            unit: timer.unit,
            next_at: seconds(timer.next),
            last_at: seconds(timer.last),
        }
    }
}
async fn timers(runner: &Runner) -> Timers {
    let listed = runner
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
        .and_then(|bytes| Ok(serde_json::from_slice::<Vec<ListedTimer>>(&bytes)?));
    match listed {
        Ok(listed) => Timers::Known(listed.into_iter().map(Timer::from).collect()),
        Err(error) => Timers::Unknown {
            why: format!("timer status unavailable: {}", brief(&error)),
        },
    }
}

/// The last run of each lane, as it stands now: a run whose process is gone was interrupted,
/// whatever it wrote down.
pub fn jobs(config: &Config) -> Vec<LaneJob> {
    let seen = shelllist_update_store::public::jobs(&config.ledger());
    let every = |job: JobSeen| {
        let lanes = Lane::ALL.iter();
        lanes
            .map(|&lane| LaneJob {
                lane,
                job: job.clone(),
            })
            .collect()
    };
    let mut jobs: Vec<LaneJob> = match seen {
        Ok(Some(jobs)) => jobs,
        Ok(None) => every(JobSeen::NotRecorded),
        Err(error) => every(JobSeen::Unreadable {
            why: format!("Update storage unavailable: {}", brief(&error)),
        }),
    };
    for job in &mut jobs {
        if let JobSeen::Recorded(job) = &mut job.job {
            interrupted(job);
        }
    }
    reconcile_stale(&mut jobs);
    jobs
}
pub(crate) fn job(config: &Config, lane: Lane) -> JobSeen {
    let job = jobs(config).into_iter().find(|it| it.lane == lane);
    job.map_or(JobSeen::NotRecorded, |it| it.job)
}
fn interrupted(job: &mut JobStatus) {
    let alive = || crate::job::alive(job.pid.into(), &job.boot_id, &job.process_start);
    if job.status == JobState::Running && !alive() {
        job.status = JobState::Interrupted;
        job.error = Some("worker exited without a terminal status".into());
    }
}
/// A warning that the tools were not looked at is over when an update of them has worked. The
/// record of it stays as it is.
fn reconcile_stale(jobs: &mut [LaneJob]) {
    let recorded = |lane| {
        jobs.iter()
            .find(|it| it.lane == lane)
            .and_then(|it| match &it.job {
                JobSeen::Recorded(job) => Some(&**job),
                _ => None,
            })
    };
    let over = recorded(Lane::AiTools)
        .zip(recorded(Lane::AiToolsStale))
        .and_then(|(update, stale)| stale_superseded_at(update, stale))
        .is_some();
    for job in jobs
        .iter_mut()
        .filter(|it| over && it.lane == Lane::AiToolsStale)
    {
        if let JobSeen::Recorded(job) = &mut job.job {
            job.phase = Phase::Current;
            job.error = None;
        }
    }
}

#[cfg(test)]
mod tests;
