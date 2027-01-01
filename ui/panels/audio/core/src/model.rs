//! The record of the panel, and what can be read from it at once.

use crate::gate::{Gate, Turning};
use crate::hand::{Hand, Wait};
use crate::level::known;
use crate::seam::{Ask, Kind, Now, Setting, Settings, ThingId, Told, Want};
use crate::text::{Text, copy, same};
use crate::twin::{Taken, Twin};

/// How long the daemon may take to answer, in milliseconds.
pub const ANSWER_MS: u64 = 5000;
/// How long a message may take that shows what was already said to be done.
pub const SHOW_MS: u64 = 2000;
/// How long reading everything may take.
pub const READ_MS: u64 = 10_000;
/// So long keys do nothing after something has changed by itself.
pub const GUARD_MS: u64 = 700;
/// So long what is heard is shown.
pub const HEARD_MS: u64 = 1500;
/// So long the last data stays when the daemon does not answer any more. One that only
/// starts again is not seen.
pub const LOST_MS: u64 = 1000;

/// So many outputs, and so many microphones, are kept at most.
pub const DEVICES: usize = 40;
/// So many programs.
pub const PROGRAMS: usize = 120;
/// A thing whose key is longer than this is not kept: a key has to be whole.
pub const LONGEST_KEY: usize = 1000;

/// No thing has this number. It stands for a microphone that is not kept.
pub const NOBODY: ThingId = ThingId(0);

/// So many of a kind are kept.
pub(crate) fn most(kind: Kind) -> usize {
    match kind {
        Kind::Output | Kind::Microphone => DEVICES,
        Kind::Program => PROGRAMS,
    }
}

/// What was told and is not kept, because there is too much of it.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Rest {
    /// So many outputs.
    pub outputs: usize,
    /// So many microphones.
    pub microphones: usize,
    /// So many programs.
    pub programs: usize,
    /// So many of the microphones are open.
    pub open: usize,
    /// Of so many nobody knows whether they are.
    pub unsure: usize,
}

impl Rest {
    /// Everything is kept.
    pub(crate) fn nothing() -> Rest {
        Rest {
            outputs: 0,
            microphones: 0,
            programs: 0,
            open: 0,
            unsure: 0,
        }
    }

    /// So many of a kind.
    pub fn of(&self, kind: Kind) -> usize {
        match kind {
            Kind::Output => self.outputs,
            Kind::Microphone => self.microphones,
            Kind::Program => self.programs,
        }
    }

    /// One more is not kept.
    pub(crate) fn count(&mut self, told: &Told) {
        match told.kind {
            Kind::Output => self.outputs = self.outputs.saturating_add(1),
            Kind::Program => self.programs = self.programs.saturating_add(1),
            Kind::Microphone => {
                self.microphones = self.microphones.saturating_add(1);
                match told.muted {
                    Some(true) => {}
                    Some(false) => self.open = self.open.saturating_add(1),
                    None => self.unsure = self.unsure.saturating_add(1),
                }
            }
        }
    }
}

/// A thing of the list.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Thing {
    /// Its number.
    pub id: ThingId,
    /// What was told of it.
    pub told: Told,
    /// What tells it from others of its name.
    pub twin: Twin,
}

/// The daemon, as far as the panel knows.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Service {
    /// It has not said anything yet.
    New,
    /// It answers.
    Well,
    /// It has just gone. What it told last stays until then.
    Lost(u64),
    /// It does not answer.
    Down,
}

/// Where a program goes.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Goes {
    /// Wherever the sound goes.
    Follows,
    /// To this output, and it stays there.
    To(ThingId),
    /// To one that is not here. It waits for it.
    Away,
}

/// A change that was asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Doing {
    /// This device is to be used.
    Using(ThingId),
    /// This microphone is to be used, so that a headset gets back to music quality.
    Music(ThingId),
    /// This program goes somewhere else.
    Sending(ThingId, Goes),
    /// This is muted, or not any more.
    Muting(ThingId, bool),
    /// A setting changes.
    Setting(Setting, bool),
}

/// What is under way.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Errand {
    /// What.
    pub doing: Doing,
    /// The name of the thing it is about, which may be gone when it ends.
    pub name: Text,
    /// The name of the output that a program goes to.
    pub to: Text,
    /// The number of the request.
    pub ask: u32,
    /// The daemon says that it is done, but no message has shown it yet.
    pub said: bool,
    /// When it ends at the latest.
    pub until: u64,
}

/// Everything is being read.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Reading {
    /// The number of the request.
    pub ask: u32,
    /// The daemon has told everything since.
    pub told: bool,
    /// When the panel gives up.
    pub until: u64,
}

/// A microphone was to be opened or shut, and nobody knows whether it was.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct UnsureGate {
    /// Which.
    pub id: ThingId,
    /// It was to be opened.
    pub open: bool,
    /// The number of the request while it has no answer: then it may still be done, at any
    /// moment.
    pub ask: Option<u32>,
    /// The number of the last request when that became so. Only a reading that was asked
    /// for later says how it is.
    pub after: u32,
}

/// A microphone was to be opened, but went before there was an answer. If it comes back, or
/// if the daemon opens whichever is in use, that may still be done.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Adrift {
    /// The key of the microphone.
    pub key: Text,
    /// The number of the request.
    pub ask: u32,
    /// As in [`UnsureGate`].
    pub after: u32,
}

/// A level was asked for, and nobody knows whether it holds.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct UnsureLevel {
    /// Of what.
    pub id: ThingId,
    /// Which.
    pub level: u32,
    /// As in [`UnsureGate`].
    pub after: u32,
}

/// What happened to the programs that played on a device that went.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Went {
    /// What it was called.
    pub name: Text,
    /// It was the output in use.
    pub output: bool,
    /// It was, or had, the microphone in use.
    pub microphone: bool,
    /// The programs that played on it.
    pub programs: Vec<ThingId>,
    /// Something was just being changed about it.
    pub half: bool,
}

/// Something that has just become silent. The next press that would undo it does nothing.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Hush {
    /// What.
    pub id: ThingId,
    /// Till then.
    pub until: u64,
}

/// What the microphone hears.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Heard {
    /// In percent of all it can hear.
    pub share: u32,
    /// So long it is shown.
    pub until: u64,
}

/// The record.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Model {
    /// The time of the last call.
    pub now: Now,
    /// The daemon.
    pub service: Service,
    /// It can do all that can be asked.
    pub whole: bool,
    /// The settings.
    pub settings: Settings,
    /// Sockets with nothing in them are listed too. A setting of the panel, not of the
    /// sound service.
    pub sockets: bool,
    /// The things, in the order of their rows. Not all have one: see [`Model::is_listed`].
    pub things: Vec<Thing>,
    /// The names that the panel has for what it shows itself: see [`Model::take_names`].
    pub taken: Vec<Taken>,
    /// See [`Rest`].
    pub rest: Rest,
    /// The output in use.
    pub output: Option<ThingId>,
    /// The microphone in use.
    pub microphone: Option<ThingId>,
    /// The chosen thing.
    pub chosen: Option<ThingId>,
    /// The level that is in the hand.
    pub hand: Option<Hand>,
    /// While the pointer holds a level: those that may be told and come from nobody else. It
    /// is the one that was there, and what was asked for since.
    pub own_levels: Vec<u32>,
    /// The levels that were asked for.
    pub waits: Vec<Wait>,
    /// Where the chosen program would go. It is only looked at.
    pub aim: Option<Goes>,
    /// The program that is marked on the picture.
    pub look: Option<ThingId>,
    /// The first of the programs or goals that is seen.
    pub from: usize,
    /// What is under way.
    pub errand: Option<Errand>,
    /// A microphone opens, or all shut.
    pub turning: Option<Turning>,
    /// Everything is being read.
    pub reading: Option<Reading>,
    /// See [`UnsureGate`]. One for each microphone at most.
    pub unsure_gates: Vec<UnsureGate>,
    /// See [`Adrift`]. One for each request at most.
    pub adrift: Vec<Adrift>,
    /// See [`UnsureLevel`]. One for each thing at most.
    pub unsure_levels: Vec<UnsureLevel>,
    /// What went last. It is told until something else is done.
    pub went: Option<Went>,
    /// Till then keys do nothing: something has changed by itself.
    pub guard: u64,
    /// No microphone is opened by the next press till then.
    pub shut: u64,
    /// See [`Hush`].
    pub hush: Option<Hush>,
    /// It was said of this microphone that it brings call quality.
    pub warned: Option<ThingId>,
    /// See [`Heard`].
    pub heard: Option<Heard>,
    /// The number of the last thing.
    pub last_thing: u32,
    /// The number of the last request.
    pub last_ask: u32,
}

/// Was this request made after that one? Their numbers begin anew some day.
pub(crate) fn is_later(ask: u32, than: u32) -> bool {
    let by = ask.wrapping_sub(than);
    by > 0 && by < 1 << 31
}

/// Where a thing stands in a list.
pub(crate) fn place_in(list: &[Thing], id: ThingId) -> Option<usize> {
    let mut i = 0;
    while i < list.len() {
        if let Some(thing) = list.get(i) {
            if thing.id == id {
                return Some(i);
            }
        }
        i = i.saturating_add(1);
    }
    None
}

/// The thing of a kind that has this key.
pub(crate) fn with_key(list: &[Thing], kind: Kind, key: &Text) -> Option<ThingId> {
    let mut i = 0;
    while i < list.len() {
        if let Some(thing) = list.get(i) {
            if thing.told.kind == kind && same(&thing.told.key, key) {
                return Some(thing.id);
            }
        }
        i = i.saturating_add(1);
    }
    None
}

/// The same for a key that may not be there.
pub(crate) fn with_some_key(list: &[Thing], kind: Kind, key: &Option<Text>) -> Option<ThingId> {
    match key {
        Some(key) => with_key(list, kind, key),
        None => None,
    }
}

/// Is it the one that is meant?
pub(crate) fn is(meant: Option<ThingId>, id: ThingId) -> bool {
    match meant {
        Some(meant) => meant == id,
        None => false,
    }
}

/// Is it among these?
pub(crate) fn holds(list: &[ThingId], id: ThingId) -> bool {
    let mut i = 0;
    while i < list.len() {
        if let Some(one) = list.get(i) {
            if *one == id {
                return true;
            }
        }
        i = i.saturating_add(1);
    }
    false
}

/// The smaller one.
fn least(a: u64, b: u64) -> u64 {
    if a < b { a } else { b }
}

/// The smaller one, if there was one.
fn sooner(due: Option<u64>, other: u64) -> Option<u64> {
    match due {
        Some(due) => Some(least(due, other)),
        None => Some(other),
    }
}

impl Model {
    /// A panel that has heard nothing yet.
    pub fn new(now: Now) -> Model {
        Model {
            now,
            service: Service::New,
            whole: false,
            settings: Settings {
                calls: None,
                pause: None,
                mute_bluetooth: None,
                mute_unplugged: None,
            },
            sockets: false,
            things: Vec::new(),
            taken: Vec::new(),
            rest: Rest::nothing(),
            output: None,
            microphone: None,
            chosen: None,
            hand: None,
            own_levels: Vec::new(),
            waits: Vec::new(),
            aim: None,
            look: None,
            from: 0,
            errand: None,
            turning: None,
            reading: None,
            unsure_gates: Vec::new(),
            adrift: Vec::new(),
            unsure_levels: Vec::new(),
            went: None,
            guard: 0,
            shut: 0,
            hush: None,
            warned: None,
            heard: None,
            last_thing: 0,
            last_ask: 0,
        }
    }

    /// A thing.
    pub fn thing(&self, id: ThingId) -> Option<&Thing> {
        match place_in(&self.things, id) {
            Some(i) => self.things.get(i),
            None => None,
        }
    }

    /// The chosen thing.
    pub fn this(&self) -> Option<&Thing> {
        match self.chosen {
            Some(id) => self.thing(id),
            None => None,
        }
    }

    /// A copy of its name; nothing if it is not here.
    pub fn name(&self, id: ThingId) -> Text {
        match self.thing(id) {
            Some(thing) => copy(&thing.told.name),
            None => Vec::new(),
        }
    }

    /// The daemon does not answer, and that is certain by now.
    pub fn is_down(&self) -> bool {
        self.service == Service::Down
    }

    /// It has just gone, and may only be starting again.
    pub(crate) fn is_lost(&self) -> bool {
        matches!(self.service, Service::Lost(_))
    }

    /// Nothing can be asked now.
    pub fn is_deaf(&self) -> bool {
        self.service != Service::Well
    }

    /// Is this device in use?
    pub fn is_used(&self, id: ThingId) -> bool {
        is(self.output, id) || is(self.microphone, id)
    }

    /// Has it a row? An empty socket has one only if the owner wants to see those, or while
    /// it is in use, or has a microphone that is open or may be.
    pub fn is_listed(&self, thing: &Thing) -> bool {
        self.sockets || !thing.told.empty || self.is_used(thing.id) || self.may_hear(thing)
    }

    /// Is it a microphone that is open, or may be?
    pub fn may_hear(&self, thing: &Thing) -> bool {
        thing.told.kind == Kind::Microphone && self.gate(thing.id) != Gate::Shut
    }

    /// The things that have a row, in their order.
    pub fn listed(&self) -> Vec<ThingId> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.things.len() {
            if let Some(thing) = self.things.get(i) {
                if self.is_listed(thing) {
                    out.push(thing.id);
                }
            }
            i = i.saturating_add(1);
        }
        out
    }

    /// The outputs that something can be sent to: not an empty socket, unless the sound goes
    /// there already.
    pub fn places(&self) -> Vec<ThingId> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.things.len() {
            if let Some(thing) = self.things.get(i) {
                let usable = !thing.told.empty || self.is_used(thing.id);
                if thing.told.kind == Kind::Output && usable {
                    out.push(thing.id);
                }
            }
            i = i.saturating_add(1);
        }
        out
    }

    /// What it is, if it is here.
    pub fn kind(&self, id: ThingId) -> Option<Kind> {
        match self.thing(id) {
            Some(thing) => Some(thing.told.kind),
            None => None,
        }
    }

    /// The device that belongs to this one: the microphone of a headset, or the headset of
    /// a microphone.
    pub fn pair(&self, thing: &Thing) -> Option<ThingId> {
        let other = match thing.told.kind {
            Kind::Output => Kind::Microphone,
            Kind::Microphone => Kind::Output,
            Kind::Program => return None,
        };
        with_some_key(&self.things, other, &thing.told.pair)
    }

    /// The output that a program is heard on.
    pub fn place(&self, thing: &Thing) -> Option<ThingId> {
        with_some_key(&self.things, Kind::Output, &thing.told.at)
    }

    /// The microphone it listens to.
    pub fn hears(&self, thing: &Thing) -> Option<ThingId> {
        with_some_key(&self.things, Kind::Microphone, &thing.told.hears)
    }

    /// Where a program goes, as it was told.
    pub fn goes(&self, thing: &Thing) -> Goes {
        match &thing.told.goal {
            Some(goal) => match with_key(&self.things, Kind::Output, &goal.key) {
                Some(id) => Goes::To(id),
                None => Goes::Away,
            },
            None => Goes::Follows,
        }
    }

    /// The things of a kind, in the order of their rows.
    pub fn all(&self, kind: Kind) -> Vec<ThingId> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.things.len() {
            if let Some(thing) = self.things.get(i) {
                if thing.told.kind == kind {
                    out.push(thing.id);
                }
            }
            i = i.saturating_add(1);
        }
        out
    }

    /// The programs that play, wherever that is.
    pub fn players(&self) -> Vec<ThingId> {
        self.programs(Kind::Output, None)
    }

    /// Those that listen, whatever they listen to.
    pub fn listeners(&self) -> Vec<ThingId> {
        self.programs(Kind::Microphone, None)
    }

    /// Those of [`Model::players`] that are heard on this output and do not rest.
    pub fn playing_on(&self, id: ThingId) -> Vec<ThingId> {
        self.programs(Kind::Output, Some(id))
    }

    /// Those that listen to this microphone.
    pub fn listening_to(&self, id: ThingId) -> Vec<ThingId> {
        self.programs(Kind::Microphone, Some(id))
    }

    /// The programs that use a kind of device; only those that use this one now, if one is
    /// named.
    fn programs(&self, kind: Kind, device: Option<ThingId>) -> Vec<ThingId> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.things.len() {
            if let Some(thing) = self.things.get(i) {
                let told = &thing.told;
                let (uses, at) = if kind == Kind::Output {
                    let at = if told.paused { None } else { self.place(thing) };
                    (told.plays, at)
                } else {
                    (told.listens, self.hears(thing))
                };
                let here = match device {
                    Some(id) => is(at, id),
                    None => true,
                };
                if told.kind == Kind::Program && uses && here {
                    out.push(thing.id);
                }
            }
            i = i.saturating_add(1);
        }
        out
    }

    /// The level that was told of a thing, if it can be one.
    pub fn told_level(&self, id: ThingId) -> Option<u32> {
        match self.thing(id) {
            Some(thing) => known(thing.told.level),
            None => None,
        }
    }

    /// The level of a thing: what the hand or a request says, or what was told.
    pub fn level(&self, id: ThingId) -> Option<u32> {
        if let Some(hand) = &self.hand {
            if hand.id == id {
                return Some(hand.level);
            }
        }
        match self.wait(id) {
            Some(wait) => Some(wait.level),
            None => self.told_level(id),
        }
    }

    /// Is it muted? `None` if nobody knows.
    pub fn muted(&self, id: ThingId) -> Option<bool> {
        match self.thing(id) {
            Some(thing) => thing.told.muted,
            None => None,
        }
    }

    /// The setting as it was told.
    pub fn setting(&self, setting: Setting) -> Option<bool> {
        match setting {
            Setting::Calls => self.settings.calls,
            Setting::Pause => self.settings.pause,
            Setting::MuteBluetooth => self.settings.mute_bluetooth,
            Setting::MuteUnplugged => self.settings.mute_unplugged,
        }
    }

    /// The headset that is in call quality, if there is one.
    pub fn in_call(&self) -> Option<ThingId> {
        let mut i = 0;
        while i < self.things.len() {
            if let Some(thing) = self.things.get(i) {
                if thing.told.kind == Kind::Output && thing.told.call {
                    return Some(thing.id);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// The microphone that leads back to music quality: another one than that of this
    /// headset, and rather one that belongs to no headset at all. An empty socket is none.
    pub fn other_microphone(&self, headset: ThingId) -> Option<ThingId> {
        let mut found = None;
        let mut i = 0;
        while i < self.things.len() {
            if let Some(thing) = self.things.get(i) {
                let other = !thing.told.empty && !is(self.pair(thing), headset);
                if thing.told.kind == Kind::Microphone && other {
                    if thing.told.pair.is_none() {
                        return Some(thing.id);
                    }
                    if found.is_none() {
                        found = Some(thing.id);
                    }
                }
            }
            i = i.saturating_add(1);
        }
        found
    }

    /// A request, with the key of the thing it is about.
    pub(crate) fn ask(&mut self, about: Option<ThingId>, want: Want) -> Ask {
        self.last_ask = self.last_ask.wrapping_add(1);
        let mut key = Vec::new();
        if let Some(id) = about {
            if let Some(thing) = self.thing(id) {
                key = copy(&thing.told.key);
            }
        }
        Ask {
            number: self.last_ask,
            key,
            want,
        }
    }

    /// The next moment at which something changes by itself, in milliseconds of
    /// [`Now::ms`]. `None` if nothing will.
    pub fn due(&self) -> Option<u64> {
        let mut due = None;
        if let Service::Lost(until) = self.service {
            due = sooner(due, until);
        }
        if let Some(errand) = &self.errand {
            due = sooner(due, errand.until);
        }
        if let Some(turning) = &self.turning {
            due = sooner(due, turning.until);
        }
        if let Some(reading) = self.reading {
            due = sooner(due, reading.until);
        }
        if let Some(heard) = self.heard {
            due = sooner(due, heard.until);
        }
        let mut i = 0;
        while i < self.waits.len() {
            if let Some(wait) = self.waits.get(i) {
                due = sooner(due, wait.until);
            }
            i = i.saturating_add(1);
        }
        due
    }
}
