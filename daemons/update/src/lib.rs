pub mod actions;
pub mod application_releases;
pub mod availability;
pub mod cli;
pub mod config;
pub mod deployed;
pub mod encoding;
pub mod fs;
pub mod generations;
mod history;
pub mod job;
pub mod locks;
pub mod manifest;
mod nix_cli;
pub mod package_plan;
pub mod pending;
pub mod policy;
pub mod policy_service;
pub mod process;
pub mod readiness;
pub mod rollback;
pub mod source;
pub mod status;
pub mod storage;
pub mod system;
pub mod transaction;
mod tree;
pub mod update;
pub mod upstream;
pub mod vendor;
pub mod worker;

#[cfg(test)]
#[path = "../tests/support/config.rs"]
mod test_config;
#[cfg(test)]
#[path = "../tests/support/metadata.rs"]
mod test_metadata;
#[cfg(test)]
#[path = "../tests/support/packages.rs"]
mod test_packages;
