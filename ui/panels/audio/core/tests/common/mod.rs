//! Devices and programs for the tests, all of them made up.

#![allow(dead_code)]

use audio_core::hand::{LevelKey, Touch};
use audio_core::model::Model;
use audio_core::news::Turn;
use audio_core::seam::*;
use audio_core::show::Word;
use audio_core::text::Text;
use audio_core::twin::Taken;

pub fn text(words: &str) -> Text {
    words.chars().map(u32::from).collect()
}

pub fn string(text: &Text) -> String {
    text.iter().filter_map(|c| char::from_u32(*c)).collect()
}

/// So many milliseconds after the start.
pub fn at(ms: u64) -> Now {
    Now {
        ms: 1_000_000 + ms,
        utc: 1_800_000_000_000 + ms as i64,
    }
}

fn thing(kind: Kind, name: &str) -> Told {
    Told {
        kind,
        key: text(&format!("key {name}")),
        name: text(name),
        full: text(&format!("{name}, all of its name")),
        shape: Shape::Unknown,
        link: Link::BuiltIn,
        empty: false,
        level: Some(60),
        muted: Some(false),
        pair: None,
        call: false,
        plays: false,
        paused: false,
        listens: false,
        at: None,
        hears: None,
        goal: None,
    }
}

pub fn output(name: &str) -> Told {
    thing(Kind::Output, name)
}

pub fn microphone(name: &str) -> Told {
    Told {
        muted: Some(true),
        level: Some(100),
        ..thing(Kind::Microphone, name)
    }
}

/// A program that plays on this output.
pub fn player(name: &str, on: &str) -> Told {
    Told {
        plays: true,
        level: Some(100),
        at: Some(text(&format!("key {on}"))),
        link: Link::Unknown,
        ..thing(Kind::Program, name)
    }
}

/// One that listens to this microphone.
pub fn listener(name: &str, to: &str) -> Told {
    Told {
        listens: true,
        hears: Some(text(&format!("key {to}"))),
        link: Link::Unknown,
        ..thing(Kind::Program, name)
    }
}

/// A socket that says that nothing is in it.
pub fn empty(told: Told) -> Told {
    Told {
        empty: true,
        link: Link::Socket,
        ..told
    }
}

/// A headset: its output and its microphone.
pub fn headset(name: &str) -> [Told; 2] {
    let ear = format!("{name} ear");
    [
        Told {
            link: Link::Bluetooth,
            pair: Some(text(&format!("key {ear}"))),
            level: Some(75),
            ..output(name)
        },
        Told {
            link: Link::Bluetooth,
            pair: Some(text(&format!("key {name}"))),
            ..microphone(&ear)
        },
    ]
}

pub fn state(things: Vec<Told>, output: &str, microphone: &str) -> State {
    let key = |name: &str| (!name.is_empty()).then(|| text(&format!("key {name}")));
    State {
        things,
        output: key(output),
        microphone: key(microphone),
        settings: Settings {
            calls: Some(true),
            pause: Some(true),
            mute_bluetooth: Some(false),
            mute_unplugged: Some(false),
        },
        whole: true,
    }
}

/// A box, a headset, a monitor, two microphones and two programs that play on the box.
pub fn room() -> State {
    let [buds, ear] = headset("Buds");
    let things = vec![
        output("Box"),
        buds,
        output("Screen"),
        microphone("Desk"),
        ear,
        player("Radio", "Box"),
        player("Web", "Box"),
    ];
    state(things, "Box", "Desk")
}

/// Changes one thing of what is told.
pub fn with(mut state: State, name: &str, change: impl FnOnce(&mut Told)) -> State {
    let mut all = state.things.iter_mut();
    let one = all.find(|it| it.name == text(name));
    change(one.expect("a thing with this name"));
    state
}

pub fn without(mut state: State, names: &[&str]) -> State {
    let gone = |it: &Told| names.iter().any(|name| it.name == text(name));
    state.things.retain(|it| !gone(it));
    state
}

/// A panel that has heard of this, and is open.
/// What the panel calls its own.
pub fn taken() -> Vec<Taken> {
    let taken = |name, over| Taken {
        name: text(name),
        over,
    };
    vec![
        taken("Programs", Some(Kind::Program)),
        taken("Microphone", Some(Kind::Microphone)),
        taken("Sound", None),
    ]
}

/// A panel that has heard nothing yet.
pub fn new_panel() -> Model {
    let mut m = Model::new(at(0));
    m.take_names(taken());
    m
}

pub fn panel_of(state: State) -> Model {
    let mut m = new_panel();
    m.hear(at(0), &News::Told(state));
    m.open(at(0));
    m
}

pub fn panel() -> Model {
    panel_of(room())
}

pub fn id_of(m: &Model, name: &str) -> ThingId {
    let mut all = m.things.iter().filter(|it| it.told.name == text(name));
    all.next().expect("a thing with this name").id
}

pub fn choose(m: &mut Model, name: &str) {
    let id = id_of(m, name);
    m.choose(m.now, id);
}

pub fn names(m: &Model) -> Vec<String> {
    m.things.iter().map(|it| string(&it.told.name)).collect()
}

pub fn chosen(m: &Model) -> String {
    string(&m.this().expect("a chosen thing").told.name)
}

/// The only request.
pub fn only(turn: &Turn) -> &Ask {
    let [ask] = &turn.asks[..] else {
        panic!("one request, not {:?}", turn.asks);
    };
    ask
}

pub fn answer(ask: u32, reply: Reply) -> News {
    News::Answer { ask, reply }
}

pub fn done(m: &mut Model, ms: u64, turn: &Turn) -> Turn {
    m.hear(at(ms), &answer(only(turn).number, Reply::Done))
}

pub fn tell(m: &mut Model, ms: u64, state: State) -> Turn {
    m.hear(at(ms), &News::Told(state))
}

/// A key while the level is in the hand.
pub fn key(m: &mut Model, key: LevelKey) -> Turn {
    m.level_key(m.now, key)
}

pub fn up() -> LevelKey {
    LevelKey::Step {
        up: true,
        fine: false,
    }
}

pub fn down() -> LevelKey {
    LevelKey::Step {
        up: false,
        fine: false,
    }
}

pub fn keep(m: &mut Model) -> Turn {
    m.keep(m.now)
}

pub fn give_back(m: &mut Model) -> Turn {
    m.give_back(m.now)
}

pub fn on(level: u32) -> Option<Touch> {
    Some(Touch { level, off: 0 })
}

/// The last thing that was said.
pub fn said(turn: &Turn) -> Option<&Word> {
    turn.says.last()
}
