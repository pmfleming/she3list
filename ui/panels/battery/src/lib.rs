//! The Battery panel: how full the battery is and when it will be empty, at which
//! charges something happens, which power mode is on, and when the computer sleeps.
//!
//! `SPECS.md` beside this crate says what the panel shows and promises. What it knows
//! and decides is in `battery-core`; here that is put into words, signs and pictures and
//! described to the shared frame. What stands behind it is a [`Source`]: [`Pretend`], a
//! made-up daemon, until the real ones are connected.
//!
//! [`SCENES`] names the states of the design and [`open`] opens one of them.

mod band;
mod board;
mod energy;
mod face;
mod health;
mod heard;
mod history;
mod ids;
mod levels;
mod panel;
mod pretend;
mod said;
mod scenes;
mod sleep;
mod source;
#[cfg(test)]
mod tests;

use battery_core::seam::News;
use frame::PanelView;
use gpui::Context;

pub use frame::words::Instead;
pub use ids::*;
pub use panel::Battery;
pub use pretend::Pretend;
pub use scenes::{MORE, SCENES, open};
pub use source::Source;

/// The panel, as a list. It says that it is asking for the battery until it is told of
/// one. `instead` has other words for its own.
pub fn battery(
    source: Box<dyn Source>,
    instead: Instead,
    cx: &mut Context<PanelView<Battery>>,
) -> PanelView<Battery> {
    let panel = Battery::new(source, instead);
    let mut view = PanelView::new(Battery::facts(), panel, cx);
    opened(&mut view, cx);
    view
}

/// The panel with the made-up daemon on an ordinary afternoon.
pub fn pretend(cx: &mut Context<PanelView<Battery>>) -> PanelView<Battery> {
    let source = Pretend::afternoon().alive();
    let told = source.told();
    let mut view = battery(Box::new(source), Instead::new(), cx);
    tell(&mut view, told, cx);
    view
}

/// The daemon has told something.
pub fn tell(view: &mut PanelView<Battery>, news: News, cx: &mut Context<PanelView<Battery>>) {
    let now = view.now(cx);
    let panel = view.panel_mut();
    panel.at(now);
    let acts = panel.hears(news);
    for act in acts {
        view.act(act, cx);
    }
}

/// The panel is opened: as a list, with the battery chosen. What is under way goes on.
pub fn opened(view: &mut PanelView<Battery>, cx: &mut Context<PanelView<Battery>>) {
    let now = view.now(cx);
    let panel = view.panel_mut();
    panel.at(now);
    let acts = panel.opens();
    for act in acts {
        view.act(act, cx);
    }
}
