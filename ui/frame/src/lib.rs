//! The shared frame of a panel: the keyboard engine (`kit-core`) joined to the
//! components (`kit`).
//!
//! [`PanelView`] is the join. What GPUI hears goes to the engine as its inputs,
//! and what the engine holds is drawn with the kit. Nothing is decided here: where
//! the marker goes, what a key does, when something is saved and what the status
//! line says are the engine's answers. If the screen does something else than the
//! engine says, the fault is in this crate.
//!
//! A panel says what it shows through [`Looks`], on top of the engine's own
//! [`Host`](kit_core::desk::Host) and [`Texts`](kit_core::desk::words::Texts):
//! signs, pictures and the order of its cards.
//!
//! What this crate adds of its own, because the engine cannot know it:
//!
//! * the time, from GPUI's executor, and one timer for whatever is due next;
//! * code points for bytes, and texts without case and accents, see [`text`];
//! * the widths of words, for a sentence that must fit its line;
//! * which text box gets the keys the engine leaves to a text;
//! * scrolling to what the engine has marked;
//! * what a key or a press was meant for, when that is gone before it comes, see [`Meant`].

mod buttons;
mod draw;
pub mod looks;
mod meant;
pub mod parts;
mod pictured;
mod stage;
pub mod text;
pub mod unsaid;
mod view;
pub mod words;

pub use draw::AROUND_BODY;
pub use looks::Looks;
pub use meant::Meant;
pub use pictured::{Own, Pictured};
pub use view::{FrameEvent, PanelView};
