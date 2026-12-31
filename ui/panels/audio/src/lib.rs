//! The Audio panel: what sounds, where, how loud, and whether a microphone is open.
//!
//! `SPECS.md` beside this crate says what the panel shows and promises. What it knows
//! and decides is in `audio-core`; here that is put into words, signs and pictures and
//! described to the shared frame. What stands behind it is a [`Source`]: [`Pretend`], a
//! made-up daemon, until the real one is connected.
//!
//! [`SCENES`] names the states of the design and [`open`] opens one of them.

mod face;
mod ids;
mod panel;
mod picture;
mod pretend;
mod said;
mod scenes;
mod source;
#[cfg(test)]
mod tests;

use audio_core::seam::News;
use frame::PanelView;
use gpui::Context;

pub use frame::words::Instead;
pub use ids::*;
pub use panel::Audio;
pub use pretend::Pretend;
pub use scenes::{SCENES, open};
pub use source::{Outside, Source};

/// The panel, as a list. It says that it is asking for the devices until it is told of
/// some. `instead` has other words for its own.
pub fn audio(
    source: Box<dyn Source>,
    instead: Instead,
    cx: &mut Context<PanelView<Audio>>,
) -> PanelView<Audio> {
    let panel = Audio::new(source, instead);
    let mut view = PanelView::new(Audio::facts(), panel, cx);
    let acts = view.panel_mut().opens();
    for act in acts {
        view.act(act, cx);
    }
    view
}

/// The panel with the made-up daemon on an ordinary morning: two outputs, a headset with
/// a microphone, and two programs.
pub fn pretend(cx: &mut Context<PanelView<Audio>>) -> PanelView<Audio> {
    let source = Pretend::full();
    let told = source.told();
    let mut view = audio(Box::new(source), Instead::new(), cx);
    tell(&mut view, &told, cx);
    opened(&mut view, cx);
    view
}

/// The daemon has told something.
pub fn tell(view: &mut PanelView<Audio>, news: &News, cx: &mut Context<PanelView<Audio>>) {
    let now = view.now(cx);
    let panel = view.panel_mut();
    panel.at(now);
    let acts = panel.hears(news);
    for act in acts {
        view.act(act, cx);
    }
}

/// The panel is opened: as a list, with the output in use chosen. What is under way goes
/// on.
pub fn opened(view: &mut PanelView<Audio>, cx: &mut Context<PanelView<Audio>>) {
    let now = view.now(cx);
    let panel = view.panel_mut();
    panel.at(now);
    let acts = panel.opens();
    for act in acts {
        view.act(act, cx);
    }
}
