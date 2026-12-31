//! The keyboard and field engine of she3list, without any user interface.
//!
//! * [`core`] is the engine: plain data and plain loops, no dependencies, no
//!   clock, no callbacks. This part is meant to be translated to Lean.
//! * `desk`, a feature that is on by default, is a thin layer for whoever
//!   builds a shell on it: finished English sentences and a loop that lets a
//!   panel answer the engine's questions.
//!
//! What the engine does is written down rule by rule in `ENGINE.md`; what is
//! promised about it stands on the code itself, as `#[contract]`, with an index
//! in `SPECS.md`.

#![forbid(unsafe_code)]

pub mod core;

#[cfg(feature = "desk")]
pub mod desk;
