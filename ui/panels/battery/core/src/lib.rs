//! What the Battery panel knows and decides: how full the battery is and when it will be
//! empty, what its past was, where its limits and levels stand, when the computer sleeps,
//! what is asked of the daemons and what the panel may say about it. `../SPECS.md`
//! describes it and lists its promises.
//!
//! Nothing here knows a user interface, a socket or a wall clock. Time comes in with
//! every call as a [`seam::Now`]; what is wanted of the outside goes out as
//! [`seam::Ask`]. What was not told is an `Option` without a value, never a 0. The code
//! keeps to the part of Rust that `kit-core` keeps to, for the same reason: it is to be
//! translated and proved.

pub mod charge;
pub mod clock;
pub mod draft;
pub mod idle;
pub mod levels;
pub mod model;
pub mod news;
pub mod past;
pub mod seam;
pub mod show;
pub mod text;
pub mod thin;
pub mod used;
pub mod wish;
