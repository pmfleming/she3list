//! she3list's components: how things look, and which part was pressed.
//!
//! A component takes plain data and draws it. What a press or a key *means* is
//! decided elsewhere: components report to a [`seam::Reporter`], and the owner
//! draws the new state. There is no focus movement, no draft and no mode here;
//! [`seam`] says what the interaction engine has to connect.
//!
//! What a component is, its name, how it stands and what it reports, it says in one
//! place, see [`declare`]. How one is written is in `WRITING.md`, all of them are in
//! `COMPONENTS.md`.
//!
//! Everything is drawn from [`tokens`] and the icons generated from `design/`.
//!
//! No component: it holds the names of the kit.

pub mod address;
pub mod assets;
mod behind;
pub mod buffer;
pub mod button;
pub mod chart;
pub mod chip;
pub mod choice;
pub mod declare;
pub mod drawn;
pub mod fan;
pub mod field_row;
pub mod fitting;
pub mod flow;
pub mod frame;
pub mod head;
mod icons;
pub mod lane;
pub mod letters;
pub mod lines;
pub mod list;
pub mod page;
pub mod picture;
pub mod question;
pub mod reason;
pub mod ring;
pub mod row;
pub mod scroll;
pub mod seam;
pub mod seek;
pub mod sheet;
pub mod slider;
pub mod status;
pub mod stepper;
pub mod switch;
pub mod tabs;
pub mod text_field;
pub mod theme;
pub mod tiles;
pub mod tip;
pub mod toast;
pub mod tokens;
pub mod vessel;

pub use icons::{Art, Cell, Fill, Icon, Sign, art, sign};

/// Loads the font. Call once at start. The application also needs
/// [`assets::Assets`] as its asset source.
pub fn init(cx: &gpui::App) -> gpui::Result<()> {
    assets::load_font(cx)
}
