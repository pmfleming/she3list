//! The states that the design draws, each with cities and weather made up for it.

use frame::PanelView;
use frame::words::{Instead, Words};
use gpui::{App, AppContext as _, Context, Entity};
use kit_core::core::ids::RowId;
use kit_core::core::input::Act;
use kit_core::core::say::Tone;
use kit_core::core::view::Goto;
use kit_core::desk::words::letters;
use time_weather_core::date::HOUR;
use time_weather_core::seam::{Air, News, Sky};
use time_weather_core::shift::MoveKey;
use time_weather_core::show::Wish;

use crate::ids::*;
use crate::panel::{Note, TimeWeather};
use crate::pretend::{MORNING, Pretend};

/// The states, in the order the design tells them.
pub const SCENES: [&str; 42] = [
    "collapsed",
    "main",
    "home",
    "far",
    "dry",
    "warmer",
    "cold",
    "held",
    "heldhome",
    "day",
    "foundone",
    "unread",
    "old",
    "noforecast",
    "partial",
    "time-main",
    "time-home",
    "time-far",
    "night",
    "time-held",
    "turn",
    "polar",
    "crowd",
    "close",
    "search",
    "letter",
    "looking",
    "found",
    "time-foundone",
    "nomatch",
    "nonet",
    "paused",
    "setting",
    "unsure",
    "estimate",
    "disagree",
    "remove",
    "refreshing",
    "settings",
    "messages",
    "time-down",
    "down",
];

type View = PanelView<TimeWeather>;

/// Opens one of [`SCENES`].
///
/// # Panics
///
/// If there is no such state.
pub fn open(scene: &str, instead: Instead, cx: &mut App) -> Entity<View> {
    cx.new(|cx| build(scene, instead, cx))
}

/// Those that show the Weather tab.
const WEATHERS: [&str; 15] = [
    "main",
    "home",
    "far",
    "dry",
    "warmer",
    "cold",
    "held",
    "heldhome",
    "day",
    "foundone",
    "unread",
    "old",
    "noforecast",
    "partial",
    "refreshing",
];

/// The city that is chosen, if it is not where the owner is.
fn chosen(scene: &str) -> Option<&'static str> {
    Some(match scene {
        "home" | "heldhome" | "day" | "time-home" | "setting" | "unsure" => "berlin",
        "far" | "time-far" | "remove" => "tokyo",
        "dry" => "seoul",
        "warmer" | "night" => "mexico",
        "cold" => "harbin",
        "polar" => "longyearbyen",
        "close" => "nairobi",
        "unread" => "prague",
        _ => return None,
    })
}

/// What is typed into the search.
fn typed(scene: &str) -> Option<&'static str> {
    Some(match scene {
        "search" => "to",
        "letter" => "o",
        "looking" => "tok",
        "nonet" => "tok",
        "found" | "foundone" | "time-foundone" => "lisbon",
        "nomatch" => "xqzt",
        _ => return None,
    })
}

/// The daemon of a scene.
fn daemon(scene: &str) -> Pretend {
    let mut all = Pretend::morning();
    match scene {
        "cold" => all.add("harbin"),
        "polar" => all.add("longyearbyen"),
        "unread" => {
            all.add("prague");
            all.of("prague").sky = Sky::Waiting;
        }
        "crowd" => {
            for key in ["longyearbyen", "prague", "delhi", "harbin"] {
                all.add(key);
            }
        }
        "close" => {
            for key in ["accra", "prague", "cairo", "nairobi"] {
                all.add(key);
            }
        }
        "estimate" => {
            all.add("porto");
            all.of("porto").saved = false;
            all.place.here = Some(letters("porto"));
        }
        "turn" => {
            // Both change at one in the morning, UTC.
            let until = (MORNING / 1440 + 1) * 1440 + HOUR;
            for key in ["lisbon", "berlin"] {
                if let Some(clock) = &mut all.of(key).clock {
                    clock.until = Some(until);
                }
            }
        }
        "old" => {
            // Read nine hours ago; since then nothing.
            for city in &mut all.cities {
                if let Sky::Read(forecast) = &mut city.sky {
                    forecast.read = MORNING - 9 * HOUR - 7;
                    forecast.now = None;
                    forecast.hours.truncate(15);
                    forecast.days.truncate(6);
                }
            }
        }
        "noforecast" => {
            let forecast = all.forecast("lisbon");
            forecast.hours.clear();
            forecast.days.clear();
        }
        "partial" => {
            let forecast = all.forecast("lisbon");
            let nothing = Air {
                warm: None,
                feels: None,
                code: None,
                light: false,
                chance: None,
                falls: None,
                wind: None,
            };
            for at in [8, 9, 10] {
                forecast.hours[at].air = nothing;
            }
            forecast.hours[14].air.warm = None;
            (forecast.hours[3].air.falls, forecast.hours[3].air.chance) = (None, None);
            forecast.hours[18].air.code = None;
            let day = &mut forecast.days[3];
            (day.high, day.low, day.code, day.chance) = (None, None, None, None);
            forecast.days[5].low = None;
        }
        "paused" => all.place.paused = true,
        "unsure" => all.place.doubt = Some(letters("berlin")),
        "nonet" => all.off = true,
        "disagree" | "settings" => all.place.disagree = true,
        _ => {}
    }
    // The picture is of a moment before the answer.
    all.mute = matches!(scene, "looking" | "setting" | "refreshing");
    all
}

fn build(scene: &str, instead: Instead, cx: &mut Context<View>) -> View {
    let words = Words::new(instead.clone());
    assert!(SCENES.contains(&scene), "no state {scene}");
    let source = daemon(scene);
    let told = source.told();
    let found = typed(scene).map(|typed| source.find(typed));
    let mut view = crate::time_weather(Box::new(source), instead, cx);
    if matches!(scene, "time-down" | "down") {
        if scene == "down" {
            crate::tell(&mut view, &told, cx);
            view.act(Act::Tab(WEATHER), cx);
        }
        crate::tell(&mut view, &News::Down, cx);
        view.act(Act::Fold(false), cx);
        return view;
    }
    crate::tell(&mut view, &told, cx);
    if scene == "collapsed" {
        return view;
    }
    if WEATHERS.contains(&scene) {
        view.act(Act::Tab(WEATHER), cx);
    }
    if scene != "found" {
        view.act(Act::Fold(false), cx);
    }
    if let Some(key) = chosen(scene) {
        choose(&mut view, key, cx);
    }
    if let (Some(typed), Some(found)) = (typed(scene), found) {
        view.look_for(&words.say(typed), cx);
        look(&mut view, scene, found, cx);
    }
    match scene {
        "held" | "time-held" => move_to(&mut view, 15 * 60, cx),
        "heldhome" => move_to(&mut view, 4 * 60, cx),
        "day" => {
            view.act(Act::Edit(HOURS, true), cx);
            for key in [MoveKey::Down].into_iter().chain(
                [MoveKey::Along {
                    on: true,
                    far: false,
                }; 3],
            ) {
                view.panel_mut().model.move_key(key);
            }
            view.act(Act::Save, cx);
        }
        "setting" => {
            let acts = view.panel_mut().wish(Wish::Here);
            act(&mut view, acts, cx);
        }
        "refreshing" => {
            let acts = view.panel_mut().wish(Wish::Read);
            act(&mut view, acts, cx);
        }
        "remove" => {
            let panel = view.panel_mut();
            panel.asked = panel.model.chosen;
            view.act(Act::Go(Goto::State(REMOVE)), cx);
        }
        "settings" => view.act(Act::Settings(None), cx),
        "messages" => {
            for (minute, tone, text) in [
                (381, Tone::Ok, "Forecasts read"),
                (396, Tone::Plain, "GeoClue and IP disagree · Lisbon kept"),
                (412, Tone::Why, "Home cannot be removed"),
                (425, Tone::Warn, "Forecasts not read · no answer"),
            ] {
                let text = words.say(text);
                view.panel_mut().notes.push(Note { minute, tone, text });
            }
            view.act(Act::Settings(Some(MESSAGES)), cx);
        }
        _ => {}
    }
    view
}

/// The search as far as the picture shows it.
fn look(
    view: &mut View,
    scene: &str,
    found: Vec<time_weather_core::seam::Told>,
    cx: &mut Context<View>,
) {
    use time_weather_core::seam::Catch;
    if matches!(scene, "letter" | "looking") {
        return;
    }
    // The words rest for a moment before they are sent.
    let panel = view.panel_mut();
    panel.at(400);
    let acts = panel.passes(400);
    act(view, acts, cx);
    let Some(ask) = view.panel().model.find.ask else {
        return;
    };
    let catch = if scene == "nonet" {
        Catch::NoNetwork
    } else {
        Catch::Places(found)
    };
    crate::tell(view, &News::Found { ask, catch }, cx);
    if matches!(scene, "found" | "foundone" | "time-foundone") {
        let first = view.panel().model.found.first().map(|it| it.id.0);
        if let Some(id) = first {
            view.choose(RowId(id), cx);
        }
    }
}

fn act(view: &mut View, acts: Vec<Act>, cx: &mut Context<View>) {
    for act in acts {
        view.act(act, cx);
    }
}

fn move_to(view: &mut View, time: u32, cx: &mut Context<View>) {
    let field = match view.panel().model.tab {
        time_weather_core::model::Tab::Time => CLOCK,
        time_weather_core::model::Tab::Weather => HOURS,
    };
    view.act(Act::Edit(field, true), cx);
    let acts = view.panel_mut().move_to(time);
    act(view, acts, cx);
    view.act(Act::Save, cx);
}

fn choose(view: &mut View, key: &str, cx: &mut Context<View>) {
    let key = letters(key);
    let cities = &view.panel().model.cities;
    let found = cities.iter().find(|it| it.told.key == key);
    let row = RowId(found.expect("a city of the scene").id.0);
    view.choose(row, cx);
}
