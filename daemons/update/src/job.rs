use crate::{
    process::Interruption,
    vendor::{Operation, Tool},
};
use anyhow::{Context, Result, bail, ensure};
pub use shelllist_update_status::Phase;
use shelllist_update_status::{
    ComponentResult, HISTORY_VERSION, JOB_SCHEMA_VERSION, JobState, JobStatus, Lane,
    NotificationOwner, RunRecord, Stored, pending::valid_plan,
};
use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// Linux stat comm may contain spaces and closing parentheses. Fields after its
/// final ')' start at state (field 3); starttime is field 22.
fn stat_identity(stat: &str) -> Option<(&str, &str)> {
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
    Some((fields.next()?, fields.nth(18)?))
}

pub(crate) fn alive(pid: u64, boot_id: &str, process_start: &str) -> bool {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .is_ok_and(|boot| boot.trim() == boot_id)
        && std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
            stat_identity(&stat)
                .is_some_and(|(state, start)| !matches!(state, "Z" | "X") && start == process_start)
        })
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn timestamp(path: &Path) -> Result<u64> {
    Ok(crate::fs::optional(path)?
        .and_then(|b| String::from_utf8(b).ok())
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0))
}
pub fn recent(stamp: u64, now: u64, interval: u64) -> bool {
    stamp > 0 && now >= stamp && now - stamp < interval
}

#[derive(Debug, PartialEq, Eq)]
pub enum Job {
    /// Observation only: publish the pending set and record the check.
    CheckOnly,
    /// Observe all sources. The timer variant is gated by time since boot.
    CheckAll {
        daily: bool,
    },
    /// The owner's Update of one published plan (its 16-hex identity).
    Update(String),
    /// Recover an interrupted deployment (rollback or update journal) under
    /// the deployment lock, exactly as the system lane does before any job.
    Recover,
    /// A rebuild's manifest and, optionally, the complete lock it deployed.
    Approve(PathBuf, Option<PathBuf>),
    Vendor(Operation),
    Runtime,
}
impl Job {
    pub fn parse(args: &[String]) -> Result<Self> {
        let (op, rest) = args.split_first().context("missing operation")?;
        Ok(match (op.as_str(), rest) {
            ("approve-current", _) => {
                ensure!(
                    matches!(rest.len(), 1 | 2) && rest.iter().all(|p| Path::new(p).is_absolute()),
                    "approval requires an absolute manifest path and optional deployed lock"
                );
                Self::Approve(PathBuf::from(&rest[0]), rest.get(1).map(PathBuf::from))
            }
            ("check", []) => Self::CheckOnly,
            ("check-all", []) => Self::CheckAll { daily: false },
            ("check-all", [schedule]) if schedule == "daily" => Self::CheckAll { daily: true },
            ("update", [plan]) => {
                ensure!(valid_plan(plan), "update requires a pending plan identity");
                Self::Update(plan.clone())
            }
            ("recover", []) => Self::Recover,
            ("ai-update", []) => Self::Vendor(Operation::Update(Tool::ALL.to_vec(), false)),
            ("ai-stale", []) => Self::Vendor(Operation::Stale),
            ("check-runtime", []) => Self::Runtime,
            _ => {
                ensure!(rest.is_empty(), "unexpected arguments");
                bail!("unknown operation: {op}")
            }
        })
    }
    pub fn collision_code(&self) -> i32 {
        if matches!(
            self,
            Self::Approve(..)
                | Self::Vendor(_)
                | Self::Update(_)
                | Self::Recover
                | Self::CheckAll { .. }
        ) {
            75
        } else {
            0
        }
    }
    pub fn timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(match self {
            Self::CheckAll { .. } => 1800,
            Self::Recover => 3600,
            _ if self.is_ai() => 2700,
            _ => 21600,
        })
    }
    pub fn operation(&self) -> &'static str {
        match self {
            Self::CheckOnly | Self::CheckAll { .. } => "check",
            Self::Update(_) => "update",
            Self::Recover => "recover",
            Self::Approve(..) => "approve-current",
            Self::Vendor(Operation::Stale) => "ai-stale",
            Self::Vendor(Operation::Update(_, true)) => "ai-check",
            Self::Vendor(_) => "ai-update",
            Self::Runtime => "check-runtime",
        }
    }
    pub fn is_ai(&self) -> bool {
        matches!(self, Self::Vendor(_))
    }
    pub fn family(&self) -> &'static str {
        if self.is_ai() { "ai-tools" } else { "system" }
    }
    pub fn lane(&self) -> Lane {
        match self {
            Self::Vendor(Operation::Stale) => Lane::AiToolsStale,
            Self::Vendor(_) => Lane::AiTools,
            _ => Lane::System,
        }
    }
}

/// How a run ends whose build was stopped for a low battery.
const BATTERY_LOW: i32 = 76;

/// CLI outcome and aggregate tool health are intentionally independent.
pub struct Outcome {
    pub exit_code: i32,
    pub status_code: i32,
    pub error: Option<String>,
}
impl Outcome {
    /// Of an operation that gave an error. A low battery is no failure of it.
    pub fn failed(error: &anyhow::Error) -> Self {
        let code = match error.downcast_ref() {
            Some(Interruption::BatteryLow) => BATTERY_LOW,
            _ => 1,
        };
        Self {
            exit_code: code,
            status_code: code,
            error: Some(format!("{error:#}").chars().take(6000).collect()),
        }
    }
    pub fn code(code: i32) -> Self {
        Self {
            exit_code: code,
            status_code: code,
            error: (code != 0).then(|| {
                format!("Update job exited with status {code}; inspect its systemd journal.")
            }),
        }
    }
}

pub struct Status {
    record: JobStatus,
    lane: Lane,
    path: PathBuf,
    /// The state directory of a run that goes into the history.
    state: Option<PathBuf>,
    pub notification_owner: NotificationOwner,
    pub components: Vec<ComponentResult>,
}
impl Status {
    /// Hold the family lock before publishing status, and retain it on return.
    pub fn start(
        state: &Path,
        job: &Job,
    ) -> Result<Option<(nix::fcntl::Flock<std::fs::File>, Self)>> {
        crate::fs::private_directory(state)?;
        let jobs = state.join("jobs");
        crate::fs::private_directory(&jobs)?;
        let Some(held) = crate::fs::lock(&jobs.join(format!("{}.lock", job.family())), true)?
        else {
            return Ok(None);
        };
        let mut status = Self::new(jobs.join(format!("{}.json", job.lane())), job)?;
        status.state = Some(state.into());
        status.save()?;
        Ok(Some((held, status)))
    }
    pub fn new(path: PathBuf, job: &Job) -> Result<Self> {
        let boot_id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?
            .trim()
            .to_owned();
        let stat = std::fs::read_to_string("/proc/self/stat")?;
        let process_start = stat_identity(&stat)
            .context("invalid or short proc stat")?
            .1
            .to_owned();
        Ok(Self {
            record: JobStatus {
                schema_version: JOB_SCHEMA_VERSION,
                id: format!(
                    "{boot_id}-{}-{process_start}-{}",
                    std::process::id(),
                    SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
                ),
                operation: job.operation().into(),
                status: JobState::Running,
                phase: Phase::Starting,
                started_at: now(),
                updated_at: now(),
                finished_at: None,
                exit_code: None,
                pid: std::process::id(),
                boot_id,
                process_start,
                error: None,
            },
            lane: job.lane(),
            path,
            state: None,
            notification_owner: Default::default(),
            components: Vec::new(),
        })
    }
    pub fn phase(&mut self, phase: Phase) -> Result<()> {
        self.record.phase = phase;
        self.record.updated_at = now();
        self.save()
    }
    fn save(&self) -> Result<()> {
        // History is published first so replacing a lane never erases its run.
        // Display storage failure must not retry or misreport an applied update.
        if let Some(state) = &self.state {
            let record = RunRecord {
                schema_version: HISTORY_VERSION,
                lane: self.lane,
                notification_owner: self.notification_owner,
                job: self.record.clone(),
                components: self.components.clone(),
            };
            if let Err(error) = crate::history::publish(state, &record) {
                eprintln!(
                    "Update history publication failed (execution outcome unchanged): {error:#}"
                );
            }
        }
        crate::fs::atomic_write(&self.path, &self.record.encode()?, 0o644)
    }
    pub fn finish_report(&mut self, outcome: Outcome) -> Result<()> {
        let code = outcome.status_code;
        self.record.status = match code {
            0 => JobState::Completed,
            130 | 137 | 143 => JobState::Interrupted,
            BATTERY_LOW => JobState::BatteryLow,
            _ => JobState::Failed,
        };
        self.record.updated_at = now();
        self.record.finished_at = Some(self.record.updated_at);
        self.record.exit_code = Some(code);
        self.record.error = outcome.error;
        self.save()
    }
}

#[cfg(test)]
mod tests {
    use super::{alive, stat_identity};

    #[test]
    fn proc_identity_handles_comm_delimiters_short_records_and_pid_reuse() {
        for state in ["S", "Z", "X"] {
            let stat = format!("123 (a tricky) name)) {state} {}42 99", "0 ".repeat(18));
            assert_eq!(stat_identity(&stat), Some((state, "42")));
        }
        for stat in ["", "123 (no end", "123 (short) S 0 1"] {
            assert_eq!(stat_identity(stat), None);
        }
        let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
        let (_, start) = stat_identity(&stat).unwrap();
        let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
        let pid = u64::from(std::process::id());
        assert!(alive(pid, boot.trim(), start));
        assert!(!alive(pid, "previous boot", start));
        assert!(!alive(pid, boot.trim(), "wrong start"));
        assert!(!alive(u64::MAX, boot.trim(), start));
    }
}
