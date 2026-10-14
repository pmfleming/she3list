use crate::vendor::{Operation, Tool};
use anyhow::{Context, Result, bail, ensure};
pub use shelllist_update_status::Phase;
use shelllist_update_status::{JOB_SCHEMA_VERSION, JobState, JobStatus};
use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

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
    Check(bool),
    Run,
    CatchUp,
    Apply,
    Approve(PathBuf),
    Vendor(Operation),
    Runtime,
}
impl Job {
    pub fn parse(args: &[String]) -> Result<Self> {
        let (op, rest) = args.split_first().context("missing operation")?;
        Ok(match (op.as_str(), rest) {
            ("check-delayed", _) => {
                ensure!(
                    rest.is_empty() || rest == ["manual"] || rest == ["auto"],
                    "check mode must be manual or auto"
                );
                Self::Check(rest == ["auto"])
            }
            ("approve-current", _) => {
                ensure!(
                    rest.len() == 1 && Path::new(&rest[0]).is_absolute(),
                    "approval requires an absolute manifest path"
                );
                Self::Approve(PathBuf::from(&rest[0]))
            }
            ("run-delayed", []) => Self::Run,
            ("catch-up-delayed", []) => Self::CatchUp,
            ("apply-delayed", []) => Self::Apply,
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
        if matches!(self, Self::Approve(_) | Self::Vendor(_)) {
            75
        } else {
            0
        }
    }
    pub fn timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(if self.is_ai() { 2700 } else { 21600 })
    }
    pub fn operation(&self) -> &'static str {
        match self {
            Self::Check(_) => "check-delayed",
            Self::Run => "run-delayed",
            Self::CatchUp => "catch-up-delayed",
            Self::Apply => "apply-delayed",
            Self::Approve(_) => "approve-current",
            Self::Vendor(Operation::Stale) => "ai-stale",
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
    pub fn lane(&self) -> &'static str {
        if matches!(self, Self::Vendor(Operation::Stale)) {
            "ai-tools-stale"
        } else {
            self.family()
        }
    }
}

/// CLI outcome and aggregate tool health are intentionally independent.
pub struct Outcome {
    pub exit_code: i32,
    pub status_code: i32,
    pub error: Option<String>,
}
impl Outcome {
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
    path: PathBuf,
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
        let status = Self::new(jobs.join(format!("{}.json", job.lane())), job)?;
        status.save()?;
        Ok(Some((held, status)))
    }
    pub fn new(path: PathBuf, job: &Job) -> Result<Self> {
        let boot_id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?
            .trim()
            .to_owned();
        let stat = std::fs::read_to_string("/proc/self/stat")?;
        let process_start = stat
            .rsplit_once(')')
            .context("invalid proc stat")?
            .1
            .split_whitespace()
            .nth(19)
            .context("short proc stat")?
            .to_owned();
        Ok(Self {
            record: JobStatus {
                schema_version: JOB_SCHEMA_VERSION,
                id: format!("{boot_id}-{}-{process_start}-{}", std::process::id(), now()),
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
            path,
        })
    }
    pub fn phase(&mut self, phase: Phase) -> Result<()> {
        self.record.phase = phase;
        self.record.updated_at = now();
        self.save()
    }
    fn save(&self) -> Result<()> {
        crate::fs::atomic_write(&self.path, &self.record.encode()?, 0o644)
    }
    pub fn finish_report(&mut self, outcome: Outcome) -> Result<()> {
        let code = outcome.status_code;
        self.record.status = match code {
            0 => JobState::Completed,
            130 | 137 | 143 => JobState::Interrupted,
            _ => JobState::Failed,
        };
        self.record.updated_at = now();
        self.record.finished_at = Some(self.record.updated_at);
        self.record.exit_code = Some(code);
        self.record.error = outcome.error;
        self.save()
    }
}
