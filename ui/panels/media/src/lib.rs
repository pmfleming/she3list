//! The Media panel: every program that plays something, what it plays and how far it
//! has come, and which of them the bar shows.
//!
//! `SPECS.md` beside this crate says what the panel shows and promises. What it knows
//! and decides is in `media-core`; here that is put into words and signs and described
//! to the shared frame. What stands behind it is a [`Source`]: [`Pretend`], a made-up
//! daemon, until the real one is connected.
//!
//! [`SCENES`] names the states of the design and [`open`] opens one of them.

mod drawn;
mod face;
mod ids;
mod panel;
mod pretend;
mod said;
mod scenes;
mod source;
#[cfg(test)]
mod tests;

use frame::PanelView;
use gpui::Context;
use media_core::seam::News;

pub use frame::words::Instead;
pub use ids::*;
pub use panel::Media;
pub use pretend::Pretend;
pub use scenes::{SCENES, open};
pub use source::Source;

/// The panel, as a list. It says that it is looking for players until it is told of
/// some. `instead` has other words for its own.
pub fn media(
    source: Box<dyn Source>,
    instead: Instead,
    cx: &mut Context<PanelView<Media>>,
) -> PanelView<Media> {
    let mut view = PanelView::new(Media::facts(), Media::new(source, instead), cx);
    let acts = view.panel_mut().opens();
    for act in acts {
        view.act(act, cx);
    }
    view
}

/// The panel with the made-up daemon on an ordinary morning.
pub fn pretend(cx: &mut Context<PanelView<Media>>) -> PanelView<Media> {
    let words = frame::words::Words::new(Instead::new());
    let source = Pretend::morning(&words);
    let players = source.told();
    let mut view = media(Box::new(source), Instead::new(), cx);
    tell(&mut view, &players, cx);
    view
}

/// The daemon has told something.
pub fn tell(view: &mut PanelView<Media>, news: &News, cx: &mut Context<PanelView<Media>>) {
    let now = view.now(cx);
    let panel = view.panel_mut();
    panel.at(now);
    let acts = panel.hears(news);
    for act in acts {
        view.act(act, cx);
    }
}

/// The panel is opened: in a new order, with the first row chosen, as a list. What is
/// under way goes on.
pub fn opened(view: &mut PanelView<Media>, cx: &mut Context<PanelView<Media>>) {
    let now = view.now(cx);
    let panel = view.panel_mut();
    panel.at(now);
    let acts = panel.opens();
    for act in acts {
        view.act(act, cx);
    }
}
