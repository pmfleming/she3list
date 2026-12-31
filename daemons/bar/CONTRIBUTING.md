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

Changes to `bar-api` must update `test_support/bar-api-v1.json` and `../../api/bar/test_support/wire-v2.txt`, and preserve the protocol registry tests. The rules for changing a message are in `../../api/bar/src/lib.rs`. Keep system effects behind domain modules and add tests for policy and normalization logic that does not require desktop hardware.

Use focused commits and document user-visible changes in `CHANGELOG.md`.
