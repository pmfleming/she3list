//! The frame does what the engine does.
//!
//! The engine has its own checks, and they are right about the engine alone. Here
//! the same made-up panel stands in a real GPUI window. A real key, a real pointer
//! and GPUI's own clock work it, and beside it runs the bare engine, which is given
//! the inputs that these ought to become. After every step
//!
//! * both engines are the same, down to their private state, and have told their
//!   panel the same things in the same order, so nothing was lost, doubled or
//!   reordered on the way in;
//! * what is drawn is what the engine says: rows, the marker, tabs, the question,
//!   every value, every text with its caret, the sentence in the status line, and
//!   who has the keyboard.
//!
//! [`checks`] runs all tables of `kit-core`'s `tests/checks.rs`. [`hands`] has what
//! those leave out, mostly the mouse. [`chance`] plays at random.

#[path = "../../../kit-core/tests/garden/mod.rs"]
mod garden;
#[path = "../../../kit/tests/tree/mod.rs"]
mod tree;

mod chance;
mod desk;
mod hands;
mod looks;

/// The tables of `kit-core`, with a [`desk::Desk`] made of the frame.
mod checks {
    use crate::desk::Desk;
    include!(concat!(env!("OUT_DIR"), "/checks.rs"));
}
