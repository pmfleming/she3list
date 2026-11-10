# Update ownership/Turso migration evidence

## Stage 1 — public contract ownership

The read request DTOs and current-state DTOs now live in
shelllist-update-status::api. bar-daemon imports the state types without changing
their JSON representation. Ownership contracts cover the session/worker split,
read-only requests, provenance, retention, recovery and downgrade boundaries.

Validation: `cargo test -p shelllist-update-status --locked` passes all six tests;
`cargo check -p bar-daemon-core --locked` passes in the bar development environment.
The workspace build-input audit passes (Rust 1.95.0, 10 locked roots, 52 shared
dependencies). No storage migration, deployment or live service action occurred.
