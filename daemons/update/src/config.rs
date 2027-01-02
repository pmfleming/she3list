use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Embedded by the Nix build; never read from caller-controlled environment/CLI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub package_registry: crate::availability::Registry,
    pub flake_directory: PathBuf,
    pub state_directory: PathBuf,
    pub ai_state_directory: PathBuf,
    pub username: String,
    pub host_name: String,
    pub runtime_path: String,
    pub manual_inputs: Vec<String>,
    pub local_build_helper: PathBuf,
    pub vendor: crate::vendor::VendorConfig,
    pub deployment_lock: PathBuf,
    pub active_system: PathBuf,
    /// The one that was started last.
    pub booted_system: PathBuf,
    pub system_profile: PathBuf,
    pub delay_seconds: u64,
    pub check_seconds: u64,
    pub stale_seconds: u64,
    pub notify_interval: u64,
    #[serde(default)]
    pub notification_owner: shelllist_update_status::NotificationOwner,
    /// Where UPower is asked. `None`: the system bus. Only a test names another one.
    #[serde(default)]
    pub system_bus: Option<String>,
}
impl Config {
    /// The configured source user; never a caller-selected account.
    pub fn user(&self) -> anyhow::Result<nix::unistd::User> {
        nix::unistd::User::from_name(&self.username)?.context("source user missing")
    }
    pub fn runner(&self) -> crate::process::Runner {
        crate::process::Runner::new(self.runtime_path.as_str())
    }
    /// What root writes down for everybody.
    pub fn ledger(&self) -> shelllist_update_store::public::Ledger {
        shelllist_update_store::public::Ledger::of(&self.state_directory)
    }
    /// Package policy, availability ledger and their locks.
    pub fn packages_directory(&self) -> PathBuf {
        self.state_directory.join("packages")
    }
    pub fn validate(&self) -> anyhow::Result<()> {
        self.package_registry.validate()?;
        for path in [
            &self.flake_directory,
            &self.state_directory,
            &self.ai_state_directory,
            &self.local_build_helper,
            &self.vendor.nixpkgs,
            &self.vendor.recipe,
            &self.vendor.extensions,
            &self.vendor.ca_bundle,
            &self.deployment_lock,
            &self.active_system,
            &self.booted_system,
            &self.system_profile,
        ]
        .into_iter()
        .chain(self.vendor.bootstrap.values())
        {
            anyhow::ensure!(
                path.is_absolute(),
                "configuration path must be absolute: {}",
                path.display()
            );
        }
        anyhow::ensure!(
            !self.username.is_empty() && !self.username.starts_with('-'),
            "invalid source user"
        );
        anyhow::ensure!(
            self.runtime_path
                .split(':')
                .all(|p| std::path::Path::new(p).is_absolute()),
            "runtime PATH must be absolute"
        );
        Ok(())
    }
}
