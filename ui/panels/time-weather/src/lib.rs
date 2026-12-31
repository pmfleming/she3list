//! The Time and weather panel: what time it is in the cities the owner has saved, and
//! what falls from the sky there.
//!
//! `SPECS.md` beside this crate says what the panel shows and promises. What it knows
//! and decides is in `time-weather-core`; here that is put into words, signs and
//! pictures and described to the shared frame. What stands behind it is a [`Source`]:
//! [`Pretend`], a made-up daemon, until the real one is connected.
//!
//! [`SCENES`] names the states of the design and [`open`] opens one of them.

mod face;
mod ground;
mod ids;
mod land;
mod panel;
mod pretend;
mod said;
mod scenes;
mod sight;
mod source;
#[cfg(test)]
mod tests;
mod wave;

use frame::PanelView;
use gpui::Context;
use time_weather_core::seam::News;

pub use frame::words::Instead;
pub use ids::*;
pub use panel::TimeWeather;
pub use pretend::Pretend;
pub use scenes::{SCENES, open};
pub use source::Source;

/// The panel, as a list. It says that it is asking for the cities until it is told of
/// some. `instead` has other words for its own.
pub fn time_weather(
    source: Box<dyn Source>,
    instead: Instead,
    cx: &mut Context<PanelView<TimeWeather>>,
) -> PanelView<TimeWeather> {
    let panel = TimeWeather::new(source, instead);
    let mut view = PanelView::new(TimeWeather::facts(), panel, cx);
    let acts = view.panel_mut().opens();
    for act in acts {
        view.act(act, cx);
    }
    view
}

/// The panel with the made-up daemon on an ordinary morning.
pub fn pretend(cx: &mut Context<PanelView<TimeWeather>>) -> PanelView<TimeWeather> {
    let source = Pretend::morning();
    let cities = source.told();
    let mut view = time_weather(Box::new(source), Instead::new(), cx);
    tell(&mut view, &cities, cx);
    view
}

/// The daemon has told something.
pub fn tell(
    view: &mut PanelView<TimeWeather>,
    news: &News,
    cx: &mut Context<PanelView<TimeWeather>>,
) {
    let now = view.now(cx);
    let panel = view.panel_mut();
    panel.at(now);
    let acts = panel.hears(news);
    for act in acts {
        view.act(act, cx);
    }
}

/// The panel is opened: as a list, with where the owner is on top and chosen. What is
/// under way goes on.
pub fn opened(view: &mut PanelView<TimeWeather>, cx: &mut Context<PanelView<TimeWeather>>) {
    let now = view.now(cx);
    let panel = view.panel_mut();
    panel.at(now);
    let acts = panel.opens();
    for act in acts {
        view.act(act, cx);
    }
}
