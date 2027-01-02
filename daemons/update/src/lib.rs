pub mod actions;
#[expect(
    clippy::disallowed_methods,
    reason = "the results of the last check are rows of JSON in the ledger until \"state into the store\""
)]
pub mod application_releases;
#[expect(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "nix takes the request and gives its answer as JSON"
)]
pub mod availability;
pub mod background;
mod battery;
pub mod building;
#[expect(
    clippy::disallowed_methods,
    reason = "the Nix module writes the configuration as JSON, and the rebuild scripts read a plan as JSON until they are a command"
)]
pub mod cli;
pub mod config;
mod connection;
#[expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "flake.lock is JSON, as Nix writes it"
)]
pub mod deployed;
#[expect(
    clippy::disallowed_types,
    reason = "the hashes of the source manifest are of JSON until the rebuild scripts are a command"
)]
pub mod encoding;
#[expect(
    clippy::disallowed_methods,
    reason = "the journals of root are JSON, as the owner decided; other state is until \"state into the store\""
)]
pub mod fs;
#[expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "nix and flake.lock give JSON, and the records beside a generation are JSON until \"state into the store\""
)]
pub mod generations;
mod history;
pub mod job;
#[expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "flake.lock is JSON, as Nix writes it"
)]
pub mod locks;
#[expect(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "the source manifest is JSON until the rebuild scripts are a command"
)]
pub mod manifest;
mod nix_cli;
#[expect(
    clippy::disallowed_methods,
    reason = "the hash of a plan is of its JSON, and Nix reads the plan as JSON"
)]
pub mod package_plan;
pub mod pending;
pub mod policy;
pub mod policy_service;
pub mod process;
pub mod reader;
pub mod rollback;
#[expect(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "flake.lock and the answers of nix are JSON, and the source manifest is until the rebuild scripts are a command"
)]
pub mod source;
#[expect(
    clippy::disallowed_methods,
    reason = "systemctl answers in JSON, and the hash in an approval is of JSON"
)]
pub mod status;
#[expect(
    clippy::disallowed_methods,
    reason = "nix answers in JSON, and the hash of the sources is of JSON"
)]
pub mod system;
pub mod transaction;
#[expect(
    clippy::disallowed_methods,
    reason = "the hash of the sources is of JSON, and the journals of root hold it"
)]
mod tree;
#[expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "flake.lock is JSON, as Nix writes it"
)]
pub mod update;
#[expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "flake.lock and the answers of nix are JSON"
)]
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
