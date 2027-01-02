use update_worker::{config, vendor};

mod cases;
#[expect(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "the played programs read and write flake.lock and the answers of nix, which are JSON"
)]
mod common;
#[path = "support/metadata.rs"]
mod metadata;
#[path = "../../app/tests/support/private_bus.rs"]
mod private_bus;
#[path = "support/config.rs"]
mod test_config;
