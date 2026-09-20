# Historical test oracles

These Python implementations are frozen regression references from version 0.1,
not production entrypoints. The Rust package does not install or execute them.
Run the reference tests with:

    PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tests/legacy -v

They do not test the Rust implementation; `cargo test` does that. Historical code
may retain issues documented in the security review. Do not run it as a privileged
worker. The old system shell oracle remains at `helpers/delayed-nixos-update.sh`
only because host cross-repository tests currently import that exact path.
