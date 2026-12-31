//! A made-up panel in the shared frame. It has every state a panel can be in, and
//! nothing behind it: every name, number and address in it is invented, and its
//! service is a clock.
//!
//! [`SCENES`] names the states and [`open`] opens one of them. The gallery draws
//! them all; the shell opens the first.

mod gear;
mod ids;
mod parts;
mod sheet;
mod vents;
mod words;

use std::collections::HashMap;

use frame::PanelView;
use gpui::{AnyView, App, AppContext as _, Context, Entity};
use kit_core::core::input::Act;
use kit_core::core::view::Goto;

pub use gear::Gear;
pub use ids::*;
pub use vents::Vents;

/// The states, in the order the design tells them.
pub const SCENES: [&str; 22] = [
    "main",
    "shut",
    "editing",
    "controls",
    "info",
    "several",
    "confirm",
    "form",
    "countdown",
    "prefs",
    "messages",
    "loading",
    "refreshing",
    "stale",
    "empty",
    "nomatch",
    "down",
    "off",
    "solo",
    "log",
    "alt",
    "sheet",
];

/// Words that are said instead of the panel's own. A picture of the same panel in
/// other words can be compared with it that way.
pub type Instead = HashMap<String, String>;

/// The panel with a list, in its first state.
pub fn gear(cx: &mut Context<PanelView<Gear>>) -> PanelView<Gear> {
    gear_with(Instead::new(), cx)
}

fn gear_with(instead: Instead, cx: &mut Context<PanelView<Gear>>) -> PanelView<Gear> {
    let mut gear = Gear::new(instead);
    PanelView::new(gear.facts(), gear, cx)
}

/// Opens one of [`SCENES`]. In "alt" the panel is as in "main": it is up to the
/// caller to hold Alt.
///
/// # Panics
///
/// If there is no such state.
pub fn open(scene: &str, instead: Instead, cx: &mut App) -> AnyView {
    if matches!(scene, "solo" | "log") {
        let vents: Entity<PanelView<Vents>> = cx.new(|cx| {
            let mut vents = Vents::new(instead);
            let mut view = PanelView::new(vents.facts(), vents, cx);
            if scene == "log" {
                view.act(Act::Go(Goto::State(LOG)), cx);
            }
            view
        });
        return vents.into();
    }
    let show = |state| vec![Act::Reset, Act::Show(state)];
    let acts = match scene {
        "main" | "alt" => vec![],
        "shut" => vec![Act::Fold(true)],
        "editing" => show(EDITING),
        "controls" => vec![Act::Tab(SET)],
        "info" => vec![Act::Tab(INFO)],
        "several" => show(SEVERAL),
        "confirm" => vec![Act::Go(Goto::State(CONFIRM))],
        "form" => vec![Act::Go(Goto::State(FORM))],
        "countdown" => vec![Act::Go(Goto::State(COUNTDOWN))],
        "prefs" => vec![Act::Settings(None)],
        "messages" => vec![Act::Settings(Some(MESSAGES))],
        "loading" => show(LOADING),
        "refreshing" => vec![Act::Go(Goto::State(REFRESHING))],
        "stale" => vec![Act::Go(Goto::State(STALE))],
        "empty" => show(EMPTY),
        "nomatch" => show(NOTHING),
        "down" => show(DOWN),
        "off" => show(OFF),
        "sheet" => show(SHEET),
        other => panic!("no state {other}"),
    };
    let gear = cx.new(|cx| {
        let mut view = gear_with(instead, cx);
        view.panel_mut().stage(scene);
        for act in acts {
            view.act(act, cx);
        }
        view
    });
    gear.into()
}
