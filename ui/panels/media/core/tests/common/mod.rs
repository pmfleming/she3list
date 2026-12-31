//! Players to tell of.
#![allow(dead_code, reason = "not every test needs all of it")]

use media_core::model::{Model, Moment, Player};
use media_core::news::Turn;
use media_core::seam::{Buttons, Can, Kind, News, PlayerId, Reply, Rules, Spot, Told, Want};
use media_core::show::Wish;
use media_core::text::Text;

pub const ALL: Can = Can {
    play: true,
    pause: true,
    seek: true,
    next: true,
    previous: true,
    raise: true,
};

pub const RULES: Rules = Rules {
    short_on_bar: false,
    short_s: 10,
};

pub fn text(s: &str) -> Text {
    s.chars().map(u32::from).collect()
}

pub fn at(now: u64) -> Moment {
    Moment { now, minute: 600 }
}

/// A piece of music of 200 seconds at 1:00, read at `seen`.
pub fn told(key: &str, title: &str, plays: bool, seen: u64) -> Told {
    Told {
        key: text(key),
        app: text(&key.to_uppercase()),
        via: text(""),
        kind: Kind::Music,
        title: text(title),
        artist: text("The Understudies"),
        album: text(""),
        art: text(""),
        plays,
        length: Some(200_000),
        place: Some(Spot { at: 60_000, seen }),
        speed: 1000,
        can: ALL,
        buttons: Buttons::Automatic,
    }
}

/// A chime of two seconds.
pub fn chime(key: &str, plays: bool, seen: u64) -> Told {
    Told {
        kind: Kind::Unknown,
        length: Some(2_000),
        place: Some(Spot { at: 0, seen }),
        ..told(key, "New message", plays, seen)
    }
}

pub fn news(players: Vec<Told>, bar: Option<&str>) -> News {
    News::Told {
        players,
        bar: bar.map(text),
        kept: None,
    }
}

pub fn kept(players: Vec<Told>, key: &str) -> News {
    News::Told {
        players,
        bar: Some(text(key)),
        kept: Some(text(key)),
    }
}

/// A panel that was told this at 1000 and is open.
pub fn open(players: Vec<Told>, bar: Option<&str>) -> Model {
    let mut m = Model::new(RULES, true);
    m.hear(at(1000), &news(players, bar));
    m.open(at(1000));
    m
}

pub fn id(m: &Model, key: &str) -> PlayerId {
    let key = text(key);
    m.players
        .iter()
        .find(|p| p.key == key)
        .expect("a player")
        .id
}

pub fn player<'a>(m: &'a Model, key: &str) -> &'a Player {
    m.player(id(m, key)).expect("a player")
}

pub fn answer(m: &mut Model, now: u64, reply: Reply) -> Turn {
    let ask = m.last_ask;
    m.hear(at(now), &News::Answer { ask, reply })
}

/// What was asked, with the keys.
pub fn wants(turn: &Turn) -> Vec<(String, Want)> {
    turn.asks
        .iter()
        .map(|a| {
            let key = a.key.iter().filter_map(|c| char::from_u32(*c)).collect();
            (key, a.want)
        })
        .collect()
}

/// Every wish there is.
pub fn wishes() -> Vec<Wish> {
    vec![
        Wish::PlayOrPause,
        Wish::PauseAll,
        Wish::Check,
        Wish::Previous,
        Wish::Next,
        Wish::Hop(-30),
        Wish::Hop(30),
        Wish::Aim,
        Wish::Jump,
        Wish::Raise,
        Wish::Audio,
        Wish::KeepHere,
        Wish::FollowOrNot,
        Wish::Buttons(Buttons::Seconds),
        Wish::Buttons(Buttons::Automatic),
        Wish::Read,
        Wish::ShortOnBar(true),
        Wish::ShortUpTo(20),
        Wish::ShowShort(false),
        Wish::ShowShort(true),
    ]
}
