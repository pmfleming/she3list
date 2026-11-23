//! Read the existing, user-owned `rebuild-report.py` ledger. Never executes a
//! rebuild, changes its outcome, or writes into the privileged worker state.
use super::{
    catalog::{Catalog, Entry},
    files,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use shelllist_update_status::{
    ComponentResult, HISTORY_DAYS, HISTORY_LIMIT, HISTORY_MAX_BYTES, JobState, JobStatus,
    NotificationOwner, Phase, RunRecord, valid_run_id,
};
use std::{
    collections::BTreeMap,
    io::{Read, Seek, SeekFrom},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

pub(super) fn directory() -> Option<PathBuf> {
    std::env::var_os("BAR_DAEMON_REBUILD_STATE_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("XDG_STATE_HOME")
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
                })
                .map(|state| state.join("nixos-rebuild"))
        })
}
fn trusted_directory(directory: &Path) -> Result<bool> {
    let metadata = match std::fs::symlink_metadata(directory) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        value => value?,
    };
    ensure!(
        metadata.is_dir()
            && metadata.uid() == rustix::process::geteuid().as_raw()
            && metadata.mode() & 0o022 == 0,
        "Untrusted manual rebuild directory"
    );
    Ok(true)
}
// Python reports include diagnostic arrays of every attempted derivation and
// copied store path. They are larger than the compact public RunRecord DTO.
// Match the store's payload bound, then persist only the fields consumed here.
pub(super) const REPORT_MAX_BYTES: usize = 512 * 1024;

#[derive(Deserialize, Serialize)]
struct Report {
    schema_version: u32,
    status: String,
    started_at: u64,
    finished_at: Option<u64>,
    exit_code: Option<i32>,
    deployed: Option<bool>,
    system_before: Option<String>,
    system_after: Option<String>,
    failed_stage: Option<String>,
    error: Option<String>,
    log: PathBuf,
    run_id: Option<String>,
    pid: Option<u32>,
    boot_id: Option<String>,
    process_start: Option<String>,
}
impl Report {
    fn decode(raw: &[u8]) -> Result<Self> {
        ensure!(
            raw.len() <= REPORT_MAX_BYTES,
            "Rebuild record exceeds read limit"
        );
        Ok(serde_json::from_slice(raw)?)
    }

    fn completed(raw: &[u8]) -> Result<Self> {
        let report = Self::decode(raw)?;
        ensure!(
            report.status != "running",
            "Running record in completed rebuild ledger"
        );
        Ok(report)
    }

    fn marker(path: &Path, owner: u32) -> Result<Self> {
        let report = Self::decode(&files::read(path, owner, HISTORY_MAX_BYTES)?)?;
        ensure!(
            report.status == "running"
                && path == Path::new(&format!("{}.run.json", report.log.display())),
            "Rebuild marker identity mismatch"
        );
        Ok(report)
    }
}

fn validate(directory: &Path, report: &Report) -> Result<(String, JobState, PathBuf)> {
    ensure!(
        report.schema_version == 1 && (1..253402300800).contains(&report.started_at),
        "Unsupported rebuild report"
    );
    ensure!(
        report.log.parent() == Some(directory),
        "Rebuild log is outside its ledger directory"
    );
    let filename = report
        .log
        .file_name()
        .and_then(|s| s.to_str())
        .context("Missing rebuild log name")?;
    let stem = [".running.log", ".success.log", ".failed.log"]
        .iter()
        .find_map(|suffix| filename.strip_suffix(suffix))
        .context("Invalid rebuild log suffix")?;
    ensure!(
        stem.starts_with("rebuild-") && valid_run_id(stem) && stem.len() < 100,
        "Invalid rebuild log name"
    );
    ensure!(
        report
            .run_id
            .as_ref()
            .is_none_or(|id| id == &format!("{}:{stem}", report.started_at)),
        "Rebuild identity mismatch"
    );
    ensure!(
        report
            .failed_stage
            .as_ref()
            .is_none_or(|stage| !stage.trim().is_empty()
                && stage.len() <= 512
                && !stage.chars().any(char::is_control)),
        "Invalid failed rebuild stage"
    );
    let id = format!("manual-{}-{stem}", report.started_at);
    let running = report.status == "running";
    let status = match (report.status.as_str(), report.exit_code) {
        ("running", _) => JobState::Running,
        ("completed", Some(0)) => JobState::Completed,
        ("failed", Some(130)) | ("interrupted", _) => JobState::Interrupted,
        ("failed", Some(code)) if code != 0 => JobState::Failed,
        _ => anyhow::bail!("Invalid rebuild outcome"),
    };
    ensure!(
        running
            || report
                .finished_at
                .is_some_and(|t| (1..253402300800).contains(&t)),
        "Missing rebuild completion time"
    );
    ensure!(
        !running
            || (report.pid.is_some_and(|pid| pid > 0)
                && report.boot_id.is_some()
                && report.process_start.is_some()),
        "Missing rebuild process identity"
    );
    Ok((id, status, directory.join(filename)))
}

#[derive(Clone, Copy)]
enum Deployment {
    Unrecorded,
    FirstRecorded,
    Changed,
    Unchanged,
}
impl Deployment {
    fn classify(
        before: &Option<String>,
        after: &Option<String>,
        deployed: Option<bool>,
    ) -> Result<Self> {
        for system in [before, after].into_iter().flatten() {
            ensure!(
                system.len() <= 512 && system.starts_with("/nix/store/") && !system.contains('\n'),
                "Invalid recorded system identity"
            );
        }
        Ok(match (deployed, before.as_deref(), after.as_deref()) {
            (Some(true), Some(before), Some(after)) if before == after => Self::Unchanged,
            (Some(true), Some(_), Some(_)) => Self::Changed,
            (Some(true), None, Some(_)) => Self::FirstRecorded,
            _ => Self::Unrecorded,
        })
    }

    fn phase(self, status: JobState) -> Phase {
        match (status, self) {
            (JobState::Running, _) => Phase::Starting,
            (_, Self::Changed | Self::FirstRecorded) => Phase::Activated,
            (JobState::Completed, Self::Unchanged) => Phase::Current,
            _ => Phase::Checking,
        }
    }

    fn completed(self) -> (&'static str, &'static str) {
        match self {
            Self::Changed | Self::FirstRecorded => ("activated", "System rebuilt successfully"),
            Self::Unchanged => ("current", "Manual rebuild completed — system unchanged"),
            Self::Unrecorded => (
                "completed",
                "Manual rebuild completed — activation not recorded",
            ),
        }
    }
}

fn entry(directory: &Path, report: Report) -> Result<Entry> {
    let (id, status, log) = validate(directory, &report)?;
    let before = report.system_before.filter(|s| !s.is_empty());
    let after = report.system_after.filter(|s| !s.is_empty());
    let deployment = Deployment::classify(&before, &after, report.deployed)?;
    let phase = deployment.phase(status);
    let mut job = JobStatus {
        schema_version: 1,
        id,
        operation: "manual-rebuild".into(),
        status,
        phase,
        started_at: report.started_at,
        updated_at: report.finished_at.unwrap_or(report.started_at),
        finished_at: report.finished_at,
        exit_code: report.exit_code,
        pid: report.pid.unwrap_or(0),
        boot_id: report.boot_id.unwrap_or_default(),
        process_start: report.process_start.unwrap_or_default(),
        error: report.error.map(|s| s.chars().take(4096).collect()),
    };
    if job.status == JobState::Failed && job.error.is_none() {
        job.error = Some(format!(
            "Rebuild failed during {}",
            report
                .failed_stage
                .as_deref()
                .unwrap_or("an unrecorded stage")
        ));
    }
    let (outcome, title) = match status {
        JobState::Running if super::jobs::is_running(&job) => {
            ("running", "Manual rebuild in progress")
        }
        JobState::Running | JobState::Interrupted => (
            "interrupted",
            "Manual rebuild interrupted — completion unknown",
        ),
        JobState::Failed if report.deployed == Some(true) => {
            ("partial", "System rebuilt; follow-up failed")
        }
        JobState::Failed => ("failed", "Manual rebuild failed"),
        _ => deployment.completed(),
    };
    let components = vec![ComponentResult {
        name: "NixOS system".into(),
        before,
        after,
        changed: matches!(deployment, Deployment::Changed),
        phase: phase.as_str().into(),
        error: None,
        incident: None,
    }];
    Ok(Entry {
        record: RunRecord {
            schema_version: 1,
            lane: "system".into(),
            notification_owner: NotificationOwner::Desktop,
            job,
            components,
        },
        outcome: outcome.into(),
        title: title.into(),
        failed_stage: report.failed_stage,
        deployed: report.deployed,
        issues: Vec::new(),
        manual_log: Some(log),
    })
}

/// Pre-database JSONL ledger. Absence is empty; other failures are reported.
fn legacy_history(path: &Path, owner: u32, catalog: &mut Catalog) -> Vec<u8> {
    files::read(path, owner, 16 * 1024 * 1024).unwrap_or_else(|error| {
        let missing = error
            .downcast_ref::<std::io::Error>()
            .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound);
        if !missing {
            catalog.record_error("Rebuild history", error);
        }
        Vec::new()
    })
}
fn is_marker(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with("rebuild-") && n.ends_with(".running.log.run.json"))
}

pub(super) fn load(directory: &Path) -> Result<Catalog> {
    if !trusted_directory(directory)? {
        return Ok(Catalog::default());
    }
    let mut catalog = Catalog {
        available: true,
        ..Default::default()
    };
    let mut records = BTreeMap::new();
    let cutoff = (crate::time::unix_ms() / 1000).saturating_sub(HISTORY_DAYS * 86400);
    let mut add = |report: Report| -> Result<()> {
        let entry = entry(directory, report)?;
        if entry.retained_since(cutoff) {
            // Terminal publication precedes marker removal. Never regress to running.
            records.entry(entry.record.job.id.clone()).or_insert(entry);
        }
        Ok(())
    };
    let history = directory.join("history.jsonl");
    let owner = rustix::process::geteuid().as_raw();
    let database = directory.join("manual-turso-v1.db");
    let cached = shelllist_update_store::Store::read_namespace(&database, "manual", false)?;
    let raw = if cached.is_some() {
        Vec::new()
    } else {
        legacy_history(&history, owner, &mut catalog)
    };
    // Parse stored rows directly, without joining and copying the entire ledger.
    let lines = cached
        .iter()
        .flatten()
        .map(|(_, payload)| payload.as_bytes())
        .chain(raw.split(|b| *b == b'\n').filter(|line| !line.is_empty()));
    for (index, line) in lines.enumerate() {
        ensure!(index < HISTORY_LIMIT, "Too many rebuild records");
        if let Err(error) = Report::completed(line).and_then(&mut add) {
            catalog.record_error("Rebuild history", error);
        }
    }
    let mut markers = 0;
    for (index, item) in std::fs::read_dir(directory)?.enumerate() {
        ensure!(index < 4096, "Rebuild directory exceeds read limit");
        let path = item?.path();
        if !is_marker(&path) {
            continue;
        }
        markers += 1;
        ensure!(markers <= 128, "Too many rebuild markers");
        if let Err(error) = Report::marker(&path, owner).and_then(&mut add) {
            catalog.record_error("Rebuild marker", error);
        }
    }
    catalog.entries = records.into_values().collect();
    Ok(catalog)
}

/// Import completed user reports only. Live markers and log bytes stay as files.
/// The reporter holds history.lock while publishing and importing its snapshot.
pub fn import_history(directory: &Path) -> Result<()> {
    ensure!(trusted_directory(directory)?, "Untrusted rebuild directory");
    let history = directory.join("history.jsonl");
    if !history.try_exists()? {
        return Ok(());
    }
    let raw = files::read(
        &history,
        rustix::process::geteuid().as_raw(),
        16 * 1024 * 1024,
    )?;
    let mut rows = Vec::new();
    for line in raw.split(|b| *b == b'\n').filter(|line| !line.is_empty()) {
        ensure!(rows.len() < HISTORY_LIMIT, "Too many rebuild records");
        let report = Report::completed(line)?;
        let payload = serde_json::to_string(&report)?;
        let record = entry(directory, report)?;
        rows.push((record.record.job.id, payload));
    }
    shelllist_update_store::Store::open(&directory.join("manual-turso-v1.db"), true, false)?
        .replace("manual", &rows)
}

pub(super) fn read_log(path: &Path) -> Result<(String, bool)> {
    ensure!(
        trusted_directory(path.parent().context("Missing log directory")?)?,
        "Rebuild log directory missing"
    );
    let mut file = files::open(path, rustix::process::geteuid().as_raw())?;
    let length = file.metadata()?.len();
    let truncated = length > 32768;
    file.seek(SeekFrom::Start(length.saturating_sub(32768)))?;
    let mut bytes = Vec::new();
    file.take(32768).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    // Do not display a partial first line from a byte-truncated tail.
    let lines: Vec<_> = text.lines().skip(usize::from(truncated)).collect();
    let start = lines.len().saturating_sub(100);
    Ok((lines[start..].join("\n"), truncated || start > 0))
}
