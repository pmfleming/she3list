//! The states that the design draws, each with players made up for it.

use frame::PanelView;
use frame::words::{Instead, Words};
use gpui::{App, AppContext as _, Context, Entity};
use kit_core::core::ids::RowId;
use kit_core::core::input::Act;
use kit_core::core::say::Tone;
use media_core::seam::{News, Reply};
use media_core::show::Wish;

use crate::ids::*;
use crate::panel::Media;
use crate::pretend::{Pretend, Who};

/// The states, in the order the design tells them.
pub const SCENES: [&str; 25] = [
    "collapsed",
    "main",
    "playing",
    "short",
    "other",
    "video",
    "podcast",
    "book",
    "seek",
    "asked",
    "radio",
    "noart",
    "stale",
    "kept",
    "many",
    "search",
    "nomatch",
    "gone",
    "unsure",
    "empty",
    "refreshing",
    "settings",
    "messages",
    "bar",
    "down",
];

type View = PanelView<Media>;

/// Opens one of [`SCENES`].
///
/// # Panics
///
/// If there is no such state.
pub fn open(scene: &str, instead: Instead, cx: &mut App) -> Entity<View> {
    cx.new(|cx| build(scene, instead, cx))
}

/// The players of a scene.
fn players(scene: &str, words: &Words) -> Pretend {
    use Who::*;
    let mut all = Pretend::default();
    let second = words.number("playing place", 104) as u64;
    match scene {
        "empty" => return all,
        "video" => all.add(words, &[Reed, Clip, Chime]),
        "many" => all.add(words, &[Reed, Cast, Clip, Book, Chime, Reel]),
        "search" => all.add(words, &[Reed, Clip, Cast, Book, Chime]),
        _ => {
            all.add(words, &[Reed, Chime]);
            all.begin(Reed);
        }
    }
    match scene {
        "podcast" | "kept" => all.add(words, &[Cast]),
        "book" => all.add(words, &[Book]),
        "radio" => all.add(words, &[Radio]),
        _ => {}
    }
    if matches!(scene, "video" | "many" | "search") {
        all.second(Reed, words.number("second place", 88) as u64);
        all.begin(Clip);
    }
    match scene {
        "podcast" => all.play(Cast, None),
        "book" => all.begin(Book),
        "radio" => all.play(Radio, None),
        "many" => {
            all.begin(Cast);
            all.play(Reed, None);
            all.play(Reel, None);
        }
        "playing" | "other" | "seek" | "asked" | "noart" | "stale" | "unsure" | "kept" => {
            all.play(Reed, Some(second));
        }
        _ => {}
    }
    match scene {
        "kept" => all.keep(Cast),
        "noart" => all.without_picture(Reed),
        _ => {}
    }
    // The picture is of a moment before the answer.
    all.mute = matches!(scene, "asked" | "refreshing" | "unsure");
    all
}

fn build(scene: &str, instead: Instead, cx: &mut Context<View>) -> View {
    let words = Words::new(instead.clone());
    let mut source = players(scene, &words);
    let first = source.told();
    source.close(Who::Reed);
    let without = source.told();
    let source = players(scene, &words);
    let mut view = crate::media(Box::new(source), instead, cx);
    if scene == "down" {
        crate::tell(&mut view, &News::Down, cx);
        view.act(Act::Fold(false), cx);
        return view;
    }
    crate::tell(&mut view, &first, cx);
    match scene {
        "collapsed" => return view,
        "other" => {
            choose(&mut view, Who::Chime, cx);
            return view;
        }
        "search" => {
            view.look_for(&words.say("lantern"), cx);
            return view;
        }
        _ => view.act(Act::Fold(false), cx),
    }
    let to = words.number("aimed place", 170) as u64;
    match scene {
        "main" | "playing" | "video" | "podcast" | "book" | "radio" | "noart" | "many"
        | "empty" => {}
        "short" => choose(&mut view, Who::Chime, cx),
        "kept" => choose(&mut view, Who::Cast, cx),
        "seek" | "asked" => {
            view.act(Act::Edit(PLACE, true), cx);
            let acts = view.panel_mut().aim_at(to);
            act(&mut view, acts, cx);
            if scene == "asked" {
                view.act(Act::Save, cx);
                view.act(Act::Tab(PLAYER), cx);
            }
        }
        "stale" => crate::tell(&mut view, &News::Silent(529), cx),
        "nomatch" => view.look_for(&words.say("anvil"), cx),
        "gone" => {
            // Its closing was said a while ago.
            let acts = view.panel_mut().hears(&without);
            let silent = |act: &Act| !matches!(act, Act::Say(..));
            act(&mut view, acts.into_iter().filter(silent).collect(), cx);
        }
        "unsure" => {
            let acts = view.panel_mut().wish(Wish::PlayOrPause);
            act(&mut view, acts, cx);
            let ask = view.panel().model.last_ask;
            let reply = Reply::Unknown;
            crate::tell(&mut view, &News::Answer { ask, reply }, cx);
        }
        "refreshing" => {
            let acts = view.panel_mut().wish(Wish::Read);
            act(&mut view, acts, cx);
        }
        "settings" => view.act(Act::Settings(None), cx),
        "messages" => {
            let panel = view.panel_mut();
            for (minute, tone, text) in [
                (511, Tone::Plain, "Lantern: a short sound, the bar stays"),
                (524, Tone::Ok, "Paper Lanterns plays"),
                (525, Tone::Ok, "Paper Lanterns paused at 1:11"),
                (529, Tone::Warn, "No news from the players since 08:47"),
            ] {
                let text = words.say(text);
                panel.notes.push(crate::panel::Note { minute, tone, text });
            }
            view.act(Act::Settings(Some(MESSAGES)), cx);
        }
        "bar" => view.act(Act::Tab(ON_BAR), cx),
        other => panic!("no state {other}"),
    }
    view
}

fn act(view: &mut View, acts: Vec<Act>, cx: &mut Context<View>) {
    for act in acts {
        view.act(act, cx);
    }
}

fn choose(view: &mut View, who: Who, cx: &mut Context<View>) {
    let players = &view.panel().model.players;
    let found = players.iter().find(|it| it.key == who.key());
    let row = RowId(found.expect("a player of the scene").id.0);
    view.choose(row, cx);
}
