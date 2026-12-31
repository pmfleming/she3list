//! One program for all tests that drive `tv`, so that it links once.
//!
//! The tests in `proofs` run the real proof tools, which Nix builds, and take
//! minutes. They are ignored unless asked for:
//!
//! ```text
//! cargo test -p tv --test suite proofs -- --ignored --test-threads 4
//! ```

mod approvals;
mod cards;
mod common;
mod gate;
mod kernel;
mod proofs;
mod scan;
mod tools;
