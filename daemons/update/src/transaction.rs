//! Write-ahead journal. A captured revision and full approval preimage travel
//! with every transaction; recovery never obtains approval identity from HEAD.
use crate::{
    config::Config,
    fs::{
        atomic_write, file_hash, hash, optional, read_json, read_regular, remove, restore,
        sync_dir, write_json,
    },
    process::Runner,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};

pub const METADATA: &[&str] = &[
    "approval.json",
    "approved-revision",
    "approved-system",
    "applied-lock-hash",
];
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Approval {
    pub revision: String,
    pub system: PathBuf,
    pub lock_hash: String,
    pub source_hash: String,
    #[serde(default)]
    pub approved_at: Option<u64>,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Phase {
    Prepared,
    LockInstalled,
    ProfileInstalled,
    BootStaged,
    Committed,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Transaction {
    pub schema_version: u32,
    pub phase: Phase,
    pub candidate: Approval,
    pub original_lock: Vec<u8>,
    pub original_system: PathBuf,
    pub original_metadata: BTreeMap<String, Option<Vec<u8>>>,
}
impl Transaction {
    pub fn begin(config: &Config, candidate: Approval) -> Result<Self> {
        ensure!(
            !Self::path(config).exists(),
            "unrecovered transaction exists"
        );
        let mut original_metadata = BTreeMap::new();
        for name in METADATA {
            original_metadata.insert(
                (*name).into(),
                optional(&config.state_directory.join(name))?,
            );
        }
        let transaction = Self {
            schema_version: 1,
            phase: Phase::Prepared,
            candidate,
            original_lock: read_regular(&config.flake_directory.join("flake.lock"))?,
            original_system: fs::canonicalize(&config.system_profile)?,
            original_metadata,
        };
        ensure!(
            is_switchable(&transaction.original_system),
            "original profile is not switchable"
        );
        transaction.save(config)?;
        Ok(transaction)
    }
    pub fn path(config: &Config) -> PathBuf {
        config.state_directory.join("transaction.json")
    }
    pub fn load(config: &Config) -> Result<Option<Self>> {
        let Some(t) = read_json::<Self>(&Self::path(config))? else {
            return Ok(None);
        };
        ensure!(
            t.schema_version == 1
                && METADATA
                    .iter()
                    .all(|name| t.original_metadata.contains_key(*name)),
            "incomplete or unsupported transaction"
        );
        Ok(Some(t))
    }
    fn save(&self, config: &Config) -> Result<()> {
        write_json(&Self::path(config), self, 0o600)
    }
    pub fn phase(&mut self, config: &Config, phase: Phase) -> Result<()> {
        self.phase = phase;
        self.save(config)
    }
    /// Stage once under the caller-held deployment/state locks, using verified lock bytes.
    pub async fn stage(&mut self, config: &Config, runner: &Runner, lock: &[u8]) -> Result<()> {
        ensure!(
            self.phase == Phase::Prepared,
            "only a prepared transaction can be staged"
        );
        ensure!(
            hash(lock) == self.candidate.lock_hash,
            "transaction lock differs from verified candidate"
        );
        crate::rollback::retain_previous(config, runner, &self.original_system).await?;
        install_lock(config, lock)?;
        self.phase(config, Phase::LockInstalled)?;
        set_profile(config, runner, &self.candidate.system).await?;
        self.phase(config, Phase::ProfileInstalled)?;
        runner
            .run(
                self.candidate.system.join("bin/switch-to-configuration"),
                &["boot"],
            )
            .await?;
        self.phase(config, Phase::BootStaged)?;
        self.publish(config)
    }
    pub fn publish(&mut self, config: &Config) -> Result<()> {
        ensure!(
            file_hash(&config.flake_directory.join("flake.lock"))? == self.candidate.lock_hash,
            "installed lock differs from verified candidate"
        );
        write_approval(config, &self.candidate)?;
        self.phase(config, Phase::Committed)
    }
    fn restore_metadata(&self, config: &Config) -> Result<()> {
        for name in METADATA {
            restore(
                &config.state_directory.join(name),
                self.original_metadata
                    .get(*name)
                    .context("missing approval preimage")?,
            )?;
        }
        Ok(())
    }
    pub async fn rollback(&self, config: &Config, runner: &Runner) -> Result<()> {
        ensure!(
            self.phase != Phase::Committed,
            "committed transaction must be finalized, not rolled back"
        );
        let cleanup = runner.cleanup();
        let live_hash = file_hash(&config.flake_directory.join("flake.lock"))?;
        ensure!(
            live_hash == self.candidate.lock_hash || live_hash == hash(&self.original_lock),
            "live lock changed outside the transaction; refusing to overwrite it during recovery"
        );
        install_lock(config, &self.original_lock)?;
        if self.phase != Phase::Prepared
            || fs::canonicalize(&config.system_profile)? != self.original_system
        {
            set_profile(config, &cleanup, &self.original_system).await?;
            cleanup
                .run(
                    self.original_system.join("bin/switch-to-configuration"),
                    &["boot"],
                )
                .await?;
        }
        self.restore_metadata(config)?;
        remove(&Self::path(config))
    }
}

async fn set_profile(config: &Config, runner: &Runner, system: &Path) -> Result<()> {
    runner
        .run(
            "nix-env",
            &[
                "--profile".as_ref(),
                config.system_profile.as_os_str(),
                "--set".as_ref(),
                system.as_os_str(),
            ],
        )
        .await?;
    Ok(())
}

pub fn write_approval(config: &Config, approval: &Approval) -> Result<()> {
    // Legacy files remain reader-compatible; one JSON file is authoritative.
    for (name, value) in [
        ("approved-revision", approval.revision.as_str()),
        (
            "approved-system",
            approval.system.to_str().context("non-UTF8 system path")?,
        ),
        ("applied-lock-hash", approval.lock_hash.as_str()),
    ] {
        atomic_write(
            &config.state_directory.join(name),
            format!("{value}\n").as_bytes(),
            0o644,
        )?;
    }
    write_json(
        &config.state_directory.join("approval.json"),
        approval,
        0o644,
    )
}
pub fn read_approval(config: &Config) -> Result<Option<Approval>> {
    read_json(&config.state_directory.join("approval.json"))
}
pub fn install_lock(config: &Config, bytes: &[u8]) -> Result<()> {
    let metadata = fs::metadata(&config.flake_directory)?;
    let mut file = tempfile::NamedTempFile::new_in(&config.state_directory)?;
    ensure!(
        file.as_file().metadata()?.dev() == metadata.dev(),
        "state and live flake must share a filesystem"
    );
    file.as_file()
        .set_permissions(fs::Permissions::from_mode(0o644))?;
    if nix::unistd::geteuid().is_root() {
        nix::unistd::fchown(
            file.as_file().as_raw_fd(),
            Some(nix::unistd::Uid::from_raw(metadata.uid())),
            Some(nix::unistd::Gid::from_raw(metadata.gid())),
        )?;
    }
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(config.flake_directory.join("flake.lock"))
        .map_err(|e| e.error)?;
    sync_dir(&config.flake_directory)?;
    sync_dir(&config.state_directory)
}
pub fn approval(revision: String, system: PathBuf, lock: &[u8], source_hash: String) -> Approval {
    Approval {
        approved_at: Some(crate::job::now()),
        revision,
        system,
        lock_hash: hash(lock),
        source_hash,
    }
}
pub fn is_switchable(path: &Path) -> bool {
    fs::metadata(path.join("bin/switch-to-configuration"))
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}
