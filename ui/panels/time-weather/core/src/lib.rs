//! What the Time and weather panel knows and decides: what time it is in each city,
//! what its forecast means, which places the search has found, what is asked of the
//! daemon and what the panel may say about it. `../SPECS.md` describes it and lists its
//! promises.
//!
//! Nothing here knows a user interface, a socket or a wall clock. Time comes in with
//! every call as a [`seam::Now`]; what is wanted of the outside goes out as
//! [`seam::Ask`]. Nor does it know the rules of time zones: how far a clock is from UTC,
//! and until when, is told with each city. The code keeps to the part of Rust that
//! `kit-core` keeps to, for the same reason: it is to be translated and proved.

pub mod date;
pub mod find;
pub mod model;
pub mod news;
pub mod seam;
pub mod shift;
pub mod show;
pub mod sky;
pub mod sun;
pub mod text;
mod wish;
