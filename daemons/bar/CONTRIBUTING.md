# Contributing

## Development environment

Use the pinned Nix development shell so PipeWire headers, libclang, and Rust tooling are available:

```sh
nix develop ../..
```

## Required checks

Before submitting a change, run:

```sh
cargo fmt -- --check
cargo clippy --all-targets -- --deny warnings
bash tools/quality-fixtures.sh
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps
```

Run them from `daemons/bar`. `quality-fixtures.sh` names every bar crate; a
`--workspace` run would cover every daemon in the repository.

The messages of `bar-api` are types in `../../api/bar`, and the rules for changing one are in `../../api/bar/src/lib.rs`. A new message gets an example in `../../api/bar/src/examples.rs`, which the tests of both sides use. Keep system effects behind domain modules and add tests for policy and normalization logic that does not require desktop hardware.

Use focused commits and document user-visible changes in `CHANGELOG.md`.
