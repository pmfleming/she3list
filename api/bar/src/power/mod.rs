//! `power-daemon`: the battery. Each subject has a table of methods of its own, because a
//! different part of the daemon serves it.
pub mod battery;
pub mod operations;
pub mod profile;
pub mod sleep;
