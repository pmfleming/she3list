//! The states that the design draws, each with devices and programs made up for it.

use audio_core::hand::LevelKey;
use audio_core::seam::{News, ThingId};
use audio_core::wish::{Walk, Wish};
use frame::PanelView;
use frame::words::{Instead, Words};
use gpui::{App, AppContext as _, Context, Entity};
use kit_core::core::ids::RowId;
use kit_core::core::input::Act;
use kit_core::core::say::Tone;
use kit_core::desk::words::{letters, string};

use crate::ids::*;
use crate::panel::{Audio, Note};
use crate::pretend::Pretend;

/// The states, in the order the design tells them.
pub const SCENES: [&str; 29] = [
    "collapsed",
    "main",
    "editing",
    "leap",
    "muted",
    "input",
    "open",
    "buds",
    "pickmic",
    "calls",
    "pick",
    "app",
    "appmuted",
    "many",
    "twins",
    "sockets",
    "search",
    "nomatch",
    "gone",
    "asked",
    "unsure",
    "unsureout",
    "none",
    "today",
    "todaymic",
    "refreshing",
    "settings",
    "messages",
    "down",
];

type View = PanelView<Audio>;

/// Opens one of [`SCENES`].
///
/// # Panics
///
/// If there is no such state.
pub fn open(scene: &str, instead: Instead, cx: &mut App) -> Entity<View> {
    cx.new(|cx| build(scene, instead, cx))
}

/// The thing that is chosen, if it is not the one the panel opens with.
fn chosen(scene: &str) -> Option<&'static str> {
    Some(match scene {
        "input" | "open" | "unsure" | "todaymic" => "mic",
        "pickmic" => "buds-mic",
        "pick" | "many" => "monitor",
        "app" | "none" => "burrow",
        "appmuted" => "tidewater",
        "twins" => "burrow-2",
        "sockets" => "wired",
        "asked" => "buds",
        _ => return None,
    })
}

/// The daemon of a scene.
fn daemon(scene: &str) -> Pretend {
    let mut all = Pretend::morning();
    let two = |all: &mut Pretend| {
        all.plays("burrow");
        all.plays("tidewater");
    };
    match scene {
        "editing" | "leap" | "muted" | "unsureout" => all.plays("tidewater"),
        "open" => {
            for key in ["burrow", "cards"] {
                all.plays(key);
                all.listens(key);
            }
        }
        "unsure" | "none" | "sockets" => all.plays("burrow"),
        "buds" | "asked" | "search" | "pickmic" | "calls" | "gone" => {
            all.comes("buds");
            two(&mut all);
        }
        "pick" => {
            all.comes("monitor");
            two(&mut all);
        }
        "app" => {
            all.comes("buds");
            all.comes("monitor");
            two(&mut all);
        }
        "appmuted" => {
            two(&mut all);
            all.of("tidewater").muted = Some(true);
        }
        "many" => many(&mut all),
        "twins" => {
            for key in ["monitor", "monitor-2"] {
                all.comes(key);
            }
            for key in ["burrow", "burrow-2"] {
                all.plays(key);
            }
            all.keeps("burrow-2", "monitor-2");
        }
        "today" | "todaymic" => all = all.of_today(),
        _ => {}
    }
    match scene {
        "leap" => all.of("speaker").level = Some(40),
        "muted" => all.of("speaker").muted = Some(true),
        "open" | "unsure" | "pickmic" => all.of("mic").muted = Some(false),
        _ => {}
    }
    if matches!(scene, "unsure" | "pickmic" | "calls" | "gone") {
        all.listens("burrow");
    }
    if matches!(scene, "buds" | "pickmic" | "calls" | "gone") {
        all.output = Some("buds".into());
    }
    if matches!(scene, "calls" | "gone") {
        all.microphone = Some("buds-mic".into());
        all.of("buds-mic").muted = Some(false);
    }
    if scene == "none" {
        all.goes("speaker");
    }
    // Says again what follows from that.
    all.changed();
    // The picture is of a moment before the answer.
    if matches!(scene, "asked" | "unsure" | "unsureout" | "refreshing") {
        all.reply = None;
    }
    all
}

/// Five outputs, one with a long name, and eight programs.
fn many(all: &mut Pretend) {
    for key in ["buds", "ears", "band", "wired", "monitor"] {
        all.comes(key);
    }
    all.of("monitor").name =
        letters("Ostrava Meridian 27Q4000 DisplayPort monitor in the back room");
    for key in [
        "burrow",
        "tidewater",
        "lantern",
        "skiff",
        "cards",
        "halyard",
        "reader",
        "notices",
    ] {
        all.plays(key);
    }
    all.keeps("tidewater", "monitor");
    all.keeps("halyard", "ears");
    all.listens("lantern");
    all.of("skiff").muted = Some(true);
    all.of("reader").level = Some(70);
}

/// Other names and other levels, for a picture with those of the design.
fn renamed(all: &mut Pretend, words: &Words) {
    let other = |text: &mut Vec<u32>| *text = letters(&words.say(&string(text)));
    for told in &mut all.things {
        other(&mut told.name);
        other(&mut told.full);
        if let Some(goal) = &mut told.goal {
            other(&mut goal.name);
        }
    }
}

fn build(scene: &str, instead: Instead, cx: &mut Context<View>) -> View {
    let words = Words::new(instead.clone());
    assert!(SCENES.contains(&scene), "no state {scene}");
    let mut source = daemon(scene);
    renamed(&mut source, &words);
    let told = source.told();
    let went = (scene == "gone").then(|| {
        source.goes("buds");
        source.told()
    });
    let mut view = crate::audio(Box::new(source), instead, cx);
    crate::tell(&mut view, &told, cx);
    view.panel_mut().model.sockets = scene == "sockets";
    // As if the panel were opened now: with the output in use.
    let acts = view.panel_mut().opens();
    run(&mut view, acts, cx);
    if scene == "collapsed" {
        return view;
    }
    if scene == "search" {
        view.look_for(&words.say("plover"), cx);
        return view;
    }
    view.act(Act::Fold(false), cx);
    if let Some(key) = chosen(scene) {
        choose(&mut view, key, cx);
    }
    if let Some(went) = went {
        crate::tell(&mut view, &went, cx);
    }
    match scene {
        "editing" | "leap" => {
            view.act(Act::Edit(LEVEL, true), cx);
            let down = LevelKey::Step {
                up: false,
                fine: false,
            };
            // From 85% to 60%, or from 40% to 100%.
            let keys = match scene {
                "leap" => vec![LevelKey::Most],
                _ => vec![down; 5],
            };
            for key in keys {
                let panel = view.panel_mut();
                let now = panel.now();
                panel.model.level_key(now, key);
            }
            again(&mut view, cx);
        }
        "app" => {
            view.act(Act::Edit(ROUTE, true), cx);
            view.panel_mut().model.move_aim(Walk::Last);
            again(&mut view, cx);
        }
        "open" => crate::tell(&mut view, &News::Heard(42), cx),
        "nomatch" => view.look_for(&words.say("violin"), cx),
        "asked" => wish(&mut view, Wish::Use, cx),
        "unsure" => {
            wish(&mut view, Wish::Gate, cx);
            later(&mut view, 6000, cx);
        }
        "unsureout" => {
            wish(&mut view, Wish::Quieter, cx);
            later(&mut view, 6000, cx);
        }
        "refreshing" => wish(&mut view, Wish::Read, cx),
        "settings" => view.act(Act::Settings(None), cx),
        "messages" => {
            let plain = Tone::Plain;
            for (minute, tone, text) in [
                (461, plain, "Plover buds went · sound on Laptop speaker"),
                (461, Tone::Ok, "Sound on Laptop speaker · 85%"),
                (478, Tone::Ok, "Laptop microphone shut"),
                (482, Tone::Warn, "Laptop speaker 80% was not confirmed"),
            ] {
                let text = words.say(text);
                view.panel_mut().notes.push(Note { minute, tone, text });
            }
            view.act(Act::Settings(Some(MESSAGES)), cx);
        }
        "down" => {
            crate::tell(&mut view, &News::Down, cx);
            later(&mut view, 1500, cx);
        }
        _ => {}
    }
    view
}

fn run(view: &mut View, acts: Vec<Act>, cx: &mut Context<View>) {
    for act in acts {
        view.act(act, cx);
    }
}

/// Draws what has just been changed in the record itself.
fn again(view: &mut View, cx: &mut Context<View>) {
    let acts = view.panel_mut().passes(0);
    run(view, acts, cx);
}

fn later(view: &mut View, ms: u64, cx: &mut Context<View>) {
    let acts = view.panel_mut().passes(ms);
    run(view, acts, cx);
}

fn wish(view: &mut View, wish: Wish, cx: &mut Context<View>) {
    let acts = view.panel_mut().wish(wish);
    run(view, acts, cx);
}

fn choose(view: &mut View, key: &str, cx: &mut Context<View>) {
    let key = letters(key);
    let things = &view.panel().model.things;
    let found = things.iter().find(|it| it.told.key == key);
    let ThingId(row) = found.expect("a thing of the scene").id;
    view.choose(RowId(row), cx);
}
