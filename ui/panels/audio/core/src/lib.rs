//! What the Audio panel knows and decides: how loud something is and what that means,
//! whether a microphone is open, what plays where, what is asked of the daemon and what the
//! panel may say about it. `../SPECS.md` describes it and lists its promises.
//!
//! Nothing here knows a user interface, a socket or a wall clock. Time comes in with every
//! call as a [`seam::Now`]; what is wanted of the outside goes out as [`seam::Ask`]. The
//! code keeps to the part of Rust that `kit-core` keeps to, for the same reason: it is to be
//! translated and proved.

pub mod gate;
pub mod hand;
pub mod level;
pub mod model;
pub mod news;
pub mod seam;
pub mod seats;
pub mod show;
pub mod text;
pub mod twin;
pub mod wish;
