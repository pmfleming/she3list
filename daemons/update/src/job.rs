use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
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
    AiUpdate,
    AiStale,
    Vendor(crate::vendor::Operation),
    Runtime,
}
impl Job {
    pub fn parse(args: &[String]) -> Result<Self> {
        let (op, rest) = args.split_first().context("missing operation")?;
        match op.as_str() {
            "check-delayed" => {
                ensure!(
                    rest.is_empty() || rest == ["manual"] || rest == ["auto"],
                    "check mode must be manual or auto"
                );
                Ok(Self::Check(rest == ["auto"]))
            }
            "approve-current" => {
                ensure!(
                    rest.len() == 1 && Path::new(&rest[0]).is_absolute(),
                    "approval requires an absolute manifest path"
                );
                Ok(Self::Approve(PathBuf::from(&rest[0])))
            }
            _ => {
                ensure!(rest.is_empty(), "unexpected arguments");
                Ok(match op.as_str() {
                    "run-delayed" => Self::Run,
                    "catch-up-delayed" => Self::CatchUp,
                    "apply-delayed" => Self::Apply,
                    "ai-update" => Self::AiUpdate,
                    "ai-stale" => Self::AiStale,
                    "check-runtime" => Self::Runtime,
                    _ => bail!("unknown operation: {op}"),
                })
            }
        }
    }
    pub fn collision_code(&self) -> i32 {
        if matches!(
            self,
            Self::Approve(_) | Self::AiUpdate | Self::AiStale | Self::Vendor(_)
        ) {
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
            Self::AiUpdate => "ai-update",
            Self::AiStale | Self::Vendor(crate::vendor::Operation::Stale) => "ai-stale",
            Self::Vendor(_) => "ai-update",
            Self::Runtime => "check-runtime",
        }
    }
    pub fn is_ai(&self) -> bool {
        matches!(self, Self::AiUpdate | Self::AiStale | Self::Vendor(_))
    }
    pub fn family(&self) -> &'static str {
        if self.is_ai() { "ai-tools" } else { "system" }
    }
    pub fn lane(&self) -> &'static str {
        if matches!(
            self,
            Self::AiStale | Self::Vendor(crate::vendor::Operation::Stale)
        ) {
            "ai-tools-stale"
        } else {
            self.family()
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    Starting,
    Checking,
    Building,
    Verifying,
    Staging,
    Staged,
    Recovering,
    Approved,
    Blocked,
    Queued,
    Ready,
    Current,
    Activated,
    Available,
    Skipped,
    Stale,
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

#[derive(Serialize)]
pub struct Status {
    schema_version: u32,
    id: String,
    operation: &'static str,
    status: &'static str,
    phase: Phase,
    started_at: u64,
    updated_at: u64,
    finished_at: Option<u64>,
    exit_code: Option<i32>,
    pid: u32,
    boot_id: String,
    process_start: String,
    error: Option<String>,
    #[serde(skip)]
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
            schema_version: 1,
            id: format!("{boot_id}-{}-{process_start}-{}", std::process::id(), now()),
            operation: job.operation(),
            status: "running",
            phase: Phase::Starting,
            started_at: now(),
            updated_at: now(),
            finished_at: None,
            exit_code: None,
            pid: std::process::id(),
            boot_id,
            process_start,
            error: None,
            path,
        })
    }
    pub fn phase(&mut self, phase: Phase) -> Result<()> {
        self.phase = phase;
        self.updated_at = now();
        self.save()
    }
    fn save(&self) -> Result<()> {
        crate::fs::write_json(&self.path, self, 0o644)
    }
    pub fn finish(&mut self, code: i32) -> Result<()> {
        self.finish_report(Outcome::code(code))
    }
    pub fn finish_report(&mut self, outcome: Outcome) -> Result<()> {
        let code = outcome.status_code;
        self.status = match code {
            0 => "completed",
            130 | 137 | 143 => "interrupted",
            _ => "failed",
        };
        self.updated_at = now();
        self.finished_at = Some(self.updated_at);
        self.exit_code = Some(code);
        self.error = outcome.error;
        self.save()
    }
}
