mod http;
mod largest;
#[expect(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "flake.lock and the source manifest under test are JSON"
)]
mod manifest;
mod power;
#[expect(
    clippy::disallowed_methods,
    reason = "the played program prints its environment as JSON"
)]
mod process;
mod reader;
mod services;
mod source;
mod source_graph;
mod state;
mod system;
#[expect(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "the journals of root are JSON, as the owner decided"
)]
mod transaction;
mod turned_off;
#[expect(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "flake.lock is JSON, as Nix writes it"
)]
mod update;
#[expect(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "the vendors answer in JSON"
)]
mod vendor;
mod worker;
