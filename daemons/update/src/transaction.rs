//! Write-ahead journal. A captured revision and full approval preimage travel
//! with every transaction; recovery never obtains approval identity from HEAD.
use crate::{
    config::Config,
    fs::{
        atomic_write, file_hash, hash, optional, read_json, read_regular, remove, restore,
        sync_dir, write_json,
    },
    nix_cli::set_profile,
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
    /// The complete lock this system was built from (`deployed::load`), when
    /// the approving rebuild recorded one. Update builds only from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deployed_lock: Option<String>,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Phase {
    Prepared,
    LockInstalled,
    ProfileInstalled,
    Activating,
    BootStaged,
    Committed,
}
/// How a transaction activates its candidate; recovery restores the original the same way.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Activation {
    /// Staged for the next boot (the retired scheduled lane).
    #[default]
    Boot,
    /// Switched now (the owner's Update).
    Switch,
}
impl Activation {
    pub fn verb(self) -> &'static str {
        match self {
            Self::Boot => "boot",
            Self::Switch => "switch",
        }
    }
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Transaction {
    pub schema_version: u32,
    pub phase: Phase,
    #[serde(default)]
    pub activation: Activation,
    pub candidate: Approval,
    pub original_lock: Vec<u8>,
    pub original_system: PathBuf,
    pub original_metadata: BTreeMap<String, Option<Vec<u8>>>,
}
impl Transaction {
    pub fn begin(config: &Config, candidate: Approval) -> Result<Self> {
        let transaction = Self::prepare(config, candidate, Activation::Boot)?;
        transaction.save(config)?;
        Ok(transaction)
    }
    pub fn begin_switch(config: &Config, candidate: Approval, approved: &Approval) -> Result<Self> {
        let transaction = Self::prepare(config, candidate, Activation::Switch)?;
        ensure!(
            hash(&transaction.original_lock) == approved.lock_hash
                && transaction.original_system == approved.system
                && fs::canonicalize(&config.active_system)? == approved.system,
            "The approved live lock or system profile changed during the build; refresh and try again"
        );
        transaction.save(config)?;
        Ok(transaction)
    }

    fn prepare(config: &Config, candidate: Approval, activation: Activation) -> Result<Self> {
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
            activation,
            candidate,
            original_lock: read_regular(&config.flake_directory.join("flake.lock"))?,
            original_system: fs::canonicalize(&config.system_profile)?,
            original_metadata,
        };
        ensure!(
            is_switchable(&transaction.original_system),
            "original profile is not switchable"
        );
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
        ensure!(
            file_hash(&config.flake_directory.join("flake.lock"))? == hash(&self.original_lock),
            "Live flake.lock changed before activation"
        );
        if self.original_lock != lock {
            install_lock(config, lock)?;
        }
        self.phase(config, Phase::LockInstalled)?;
        set_profile(runner, &config.system_profile, &self.candidate.system).await?;
        self.phase(config, Phase::ProfileInstalled)?;
        if self.activation == Activation::Switch {
            self.phase(config, Phase::Activating)?;
        }
        runner
            .run(
                self.candidate.system.join("bin/switch-to-configuration"),
                &[self.activation.verb()],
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
        if self.activation == Activation::Switch {
            ensure!(
                fs::canonicalize(&config.active_system)? == self.candidate.system
                    && fs::canonicalize(&config.system_profile)? == self.candidate.system,
                "activation did not select the built system"
            );
        }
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
        if self.activation == Activation::Switch {
            if fs::canonicalize(&config.system_profile).ok().as_ref() != Some(&self.original_system)
            {
                set_profile(&cleanup, &config.system_profile, &self.original_system).await?;
            }
            if matches!(
                self.phase,
                Phase::ProfileInstalled | Phase::Activating | Phase::BootStaged
            ) || fs::canonicalize(&config.active_system).ok().as_ref()
                != Some(&self.original_system)
            {
                cleanup
                    .run(
                        self.original_system.join("bin/switch-to-configuration"),
                        &["switch"],
                    )
                    .await?;
            }
            ensure!(
                fs::canonicalize(&config.active_system)? == self.original_system
                    && fs::canonicalize(&config.system_profile)? == self.original_system,
                "the original system could not be verified after recovery"
            );
            // Runtime recovery must proceed even if the owner edited or removed
            // their working-tree lock while the switch ran.
            if self.candidate.lock_hash != hash(&self.original_lock)
                && file_hash(&config.flake_directory.join("flake.lock"))
                    .is_ok_and(|hash| hash == self.candidate.lock_hash)
            {
                install_lock(config, &self.original_lock)?;
            }
            self.restore_metadata(config)?;
            return remove(&Self::path(config));
        }
        let live_hash = file_hash(&config.flake_directory.join("flake.lock"))?;
        ensure!(
            live_hash == self.candidate.lock_hash || live_hash == hash(&self.original_lock),
            "live lock changed outside the transaction; refusing to overwrite it during recovery"
        );
        install_lock(config, &self.original_lock)?;
        if self.phase != Phase::Prepared
            || fs::canonicalize(&config.system_profile)? != self.original_system
        {
            set_profile(&cleanup, &config.system_profile, &self.original_system).await?;
            cleanup
                .run(
                    self.original_system.join("bin/switch-to-configuration"),
                    &[self.activation.verb()],
                )
                .await?;
        }
        self.restore_metadata(config)?;
        remove(&Self::path(config))
    }
}

/// Finish a previously committed update or restore an incomplete activation.
/// The caller owns the deployment lock throughout.
pub async fn recover(config: &Config, runner: &Runner) -> Result<()> {
    let Some(mut tx) = Transaction::load(config)? else {
        return Ok(());
    };
    if tx.phase == Phase::BootStaged
        && fs::canonicalize(&config.active_system).is_ok_and(|system| system == tx.candidate.system)
        && file_hash(&config.flake_directory.join("flake.lock"))
            .is_ok_and(|hash| hash == tx.candidate.lock_hash)
        && (tx.activation != Activation::Switch
            || fs::canonicalize(&config.system_profile)
                .is_ok_and(|system| system == tx.candidate.system))
    {
        tx.publish(config)?;
    }
    if tx.phase == Phase::Committed {
        remove(&Transaction::path(config))
    } else {
        tx.rollback(config, runner).await
    }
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
        deployed_lock: None,
    }
}
pub fn is_switchable(path: &Path) -> bool {
    fs::metadata(path.join("bin/switch-to-configuration"))
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}
