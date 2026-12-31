//! Every kit component in every state, with made-up data.
//!
//! [`scenes`] is what the `gallery` program shows and what the screenshot tests
//! compare. Nothing here is taken from a real device, network or person, and
//! nothing may be: the pictures are part of the public repository.

mod charts;
pub mod demo;
mod levels;
mod parts;
mod playing;
mod scenes;

pub use scenes::{Scene, Step, media_state, scenes, state, battery_state, time_state};
