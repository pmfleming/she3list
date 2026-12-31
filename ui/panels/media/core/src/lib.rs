//! What the Media panel knows and decides: which players there are, how far each has
//! come, what is asked of them and what the panel may say about it. `../SPECS.md`
//! describes it and lists its promises.
//!
//! Nothing here knows a user interface, a socket or a wall clock. Time comes in as a
//! number with every call; what is wanted of the outside goes out as [`seam::Ask`].
//! The code keeps to the part of Rust that `kit-core` keeps to, for the same reason:
//! it is to be translated and proved.

pub mod aim;
pub mod model;
pub mod news;
pub mod seam;
pub mod show;
pub mod text;
pub mod time;
mod wish;
