use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Embedded by the Nix build; never read from caller-controlled environment/CLI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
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
    pub system_profile: PathBuf,
    pub delay_seconds: u64,
    pub check_seconds: u64,
    pub stale_seconds: u64,
    pub notify_interval: u64,
}
impl Config {
    pub fn validate(&self) -> anyhow::Result<()> {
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
            &self.system_profile,
        ] {
            anyhow::ensure!(
                path.is_absolute(),
                "configuration path must be absolute: {}",
                path.display()
            );
        }
        for path in self.vendor.bootstrap.values() {
            anyhow::ensure!(path.is_absolute(), "bootstrap path must be absolute");
        }
        anyhow::ensure!(
            !self.username.is_empty() && !self.username.starts_with('-'),
            "invalid source user"
        );
        anyhow::ensure!(
            self.runtime_path
                .split(':')
                .all(|p| !p.is_empty() && std::path::Path::new(p).is_absolute()),
            "runtime PATH must be absolute"
        );
        Ok(())
    }
}
