//! A made-up daemon. It does what the real one does and also what `SPECS.md` says the
//! real one still lacks. Every device and every program is invented here.

use audio_core::seam::{
    Ask, Goal, Kind, Link, News, Reply, Setting, Settings, Shape, State, Told, Want,
};
use audio_core::text::Text;
use kit_core::desk::words::{letters, string};

use crate::source::Source;

/// When the made-up day begins, in minutes: Tuesday 19 January 2027, 08:05.
const MORNING: i64 = 20_837 * 1440 + 485;
/// What is heard is told so often, in milliseconds.
const HEARS: u64 = 700;

/// How long something takes, in milliseconds.
fn takes(want: &Want) -> u64 {
    match want {
        Want::Read => 1200,
        Want::Level { .. } | Want::Step(_) => 60,
        Want::Mute(_) => 350,
        Want::Shut | Want::Open => 500,
        Want::Use => 900,
        Want::Send(_) => 700,
        Want::Set(..) => 500,
    }
}

/// Nothing is known of it but its kind and what it is called.
fn thing(kind: Kind, key: &str, name: &str, full: &str, shape: Shape) -> Told {
    Told {
        kind,
        key: letters(key),
        name: letters(name),
        full: letters(full),
        shape,
        link: Link::Unknown,
        empty: false,
        level: Some(100),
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

/// A device of the made-up computer.
fn device(key: &str) -> Told {
    let output = |name, full, shape, link, level| Told {
        link,
        level: Some(level),
        ..thing(Kind::Output, key, name, full, shape)
    };
    let microphone = |name, full, shape, link| Told {
        link,
        muted: Some(true),
        ..thing(Kind::Microphone, key, name, full, shape)
    };
    let of = |other: &str, told| Told {
        pair: Some(letters(other)),
        ..told
    };
    use Link::{Bluetooth, BuiltIn, Display, Socket};
    match key {
        "speaker" => output(
            "Laptop speaker",
            "Halden HD Audio Controller Speaker",
            Shape::Computer,
            BuiltIn,
            85,
        ),
        "mic" => microphone(
            "Laptop microphone",
            "Halden HD Audio Controller Digital Microphone",
            Shape::Microphone,
            BuiltIn,
        ),
        "buds" => of(
            "buds-mic",
            output("Plover buds", "Plover buds", Shape::Buds, Bluetooth, 75),
        ),
        "buds-mic" => of(
            "buds",
            microphone(
                "Plover buds microphone",
                "Plover buds",
                Shape::HeadsetMicrophone,
                Bluetooth,
            ),
        ),
        "ears" => of(
            "ears-mic",
            output(
                "Fenn over-ears",
                "Fenn over-ears",
                Shape::Buds,
                Bluetooth,
                54,
            ),
        ),
        "ears-mic" => of(
            "ears",
            microphone(
                "Fenn over-ears microphone",
                "Fenn over-ears",
                Shape::HeadsetMicrophone,
                Bluetooth,
            ),
        ),
        "band" => output(
            "Sorrel",
            "Sorrel headband",
            Shape::Headphones,
            Bluetooth,
            31,
        ),
        "wired" => output(
            "Wired headphones",
            "Halden HD Audio Controller Headphones",
            Shape::Plug,
            Socket,
            48,
        ),
        "line" => Told {
            link: Socket,
            ..microphone(
                "Wired microphone",
                "Halden HD Audio Controller Line In",
                Shape::Microphone,
                Socket,
            )
        },
        "monitor" => output(
            "Desk monitor",
            "Halden High Definition Audio Controller",
            Shape::Monitor,
            Display,
            40,
        ),
        // Another one of the same make.
        "monitor-2" => output(
            "Desk monitor",
            "Halden USB Audio",
            Shape::Monitor,
            Link::Usb,
            55,
        ),
        _ => panic!("no such device: {key}"),
    }
}

/// The sockets of the made-up computer, and what they are called while nothing is in them.
const SOCKETS: [(&str, &str); 2] = [("wired", "Headphone socket"), ("line", "Microphone socket")];

/// A socket with nothing in it.
fn socket((key, name): (&str, &str)) -> Told {
    Told {
        empty: true,
        name: letters(name),
        ..device(key)
    }
}

/// A program of the made-up computer.
fn program(key: &str) -> Told {
    let (name, title, shape) = match key {
        "burrow" => ("Burrow", "A talk about tides", Shape::Browser),
        // It plays twice.
        "burrow-2" => ("Burrow", "Weekly round", Shape::Browser),
        "tidewater" => ("Tidewater", "The Quiet Hours, episode 12", Shape::Player),
        "lantern" => ("Lantern", "Weekly round", Shape::Browser),
        "skiff" => ("Skiff", "Playback", Shape::Browser),
        "cards" => ("Word cards", "Card 12", Shape::Cards),
        "halyard" => ("Halyard", "Finished", Shape::Code),
        "reader" => ("Reads aloud", "A page", Shape::Speech),
        "notices" => ("Notification sounds", "Notification", Shape::Notices),
        _ => panic!("no such program: {key}"),
    };
    Told {
        plays: true,
        ..thing(Kind::Program, key, name, title, shape)
    }
}

/// The made-up daemon.
pub struct Pretend {
    pub(crate) things: Vec<Told>,
    pub(crate) output: Option<String>,
    pub(crate) microphone: Option<String>,
    pub(crate) settings: Settings,
    pub(crate) whole: bool,
    /// What it does with requests. `None`: it takes them and never answers. A
    /// [`Reply::Done`] is what a daemon is for; the others do nothing.
    pub(crate) reply: Option<Reply>,
    /// Somebody opens the Bluetooth panel.
    pub(crate) opens: bool,
    works: Vec<(u64, Ask)>,
    /// When what is heard is told next.
    beats: Option<u64>,
    /// The levels of headsets in the other quality.
    others: Vec<(String, i64)>,
}

impl Pretend {
    /// An ordinary morning: the sound of the computer itself, and nothing plays.
    pub fn morning() -> Self {
        let mut all = Self {
            things: Vec::new(),
            output: Some("speaker".into()),
            microphone: Some("mic".into()),
            settings: Settings {
                calls: Some(true),
                pause: Some(true),
                mute_bluetooth: Some(false),
                mute_unplugged: Some(false),
            },
            whole: true,
            reply: Some(Reply::Done),
            opens: false,
            works: Vec::new(),
            beats: None,
            others: vec![("buds".into(), 60), ("ears".into(), 40)],
        };
        all.comes("speaker");
        all.comes("mic");
        all.things.extend(SOCKETS.map(socket));
        all
    }

    /// A morning with more: a headset, a monitor, and two programs that play.
    pub fn full() -> Self {
        let mut all = Self::morning();
        all.comes("buds");
        all.comes("monitor");
        all.plays("burrow");
        all.plays("tidewater");
        all.listens("burrow");
        all
    }

    /// Only what today's daemon knows.
    #[must_use]
    pub fn of_today(mut self) -> Self {
        self.whole = false;
        self
    }

    /// A device is connected, with its microphone if it has one.
    pub(crate) fn comes(&mut self, key: &str) {
        let told = device(key);
        let pair = told.pair.as_ref().map(|it| string(it));
        self.things.retain(|it| it.key != told.key);
        self.things.push(told);
        if let Some(pair) = pair.filter(|it| self.find(it).is_none()) {
            self.comes(&pair);
        }
        self.settle();
    }

    /// A program begins to play.
    pub(crate) fn plays(&mut self, key: &str) {
        self.things.push(program(key));
        self.settle();
    }

    /// The program listens too.
    pub(crate) fn listens(&mut self, key: &str) {
        self.of(key).listens = true;
        self.settle();
    }

    /// The program stays on this output, which is here.
    pub(crate) fn keeps(&mut self, key: &str, output: &str) {
        let name = self.of(output).name.clone();
        self.of(key).goal = Some(Goal {
            key: letters(output),
            name,
        });
        self.settle();
    }

    /// Something was changed by hand: what follows from it is made anew.
    pub(crate) fn changed(&mut self) {
        self.settle();
    }

    /// A program ends.
    #[cfg(test)]
    pub(crate) fn ends(&mut self, key: &str) {
        self.things.retain(|it| string(&it.key) != key);
        self.settle();
    }

    fn find(&self, key: &str) -> Option<&Told> {
        self.things.iter().find(|it| string(&it.key) == key)
    }

    pub(crate) fn of(&mut self, key: &str) -> &mut Told {
        let found = self.things.iter_mut().find(|it| string(&it.key) == key);
        found.expect("only what is here is asked for")
    }

    /// The first device of a kind that can be used.
    fn next(&self, kind: Kind) -> Option<String> {
        let usable = |it: &&Told| {
            let headset = it.kind == Kind::Microphone && it.pair.is_some();
            it.kind == kind && !it.empty && (!headset || self.settings.calls != Some(false))
        };
        let found = self.things.iter().find(usable);
        found.map(|it| string(&it.key))
    }

    /// A device goes, with its microphone. What was heard on it goes on elsewhere, or
    /// rests.
    pub(crate) fn goes(&mut self, key: &str) {
        let Some(old) = self.find(key).cloned() else {
            return;
        };
        let pair = old.pair.as_ref().map(|it| string(it));
        let went = |it: &str| it == key || Some(it) == pair.as_deref();
        let played = self.output.as_deref().is_some_and(went);
        for program in self.things.iter_mut().filter(|it| it.plays) {
            let on = program.at.as_ref().map(|it| string(it));
            let rests = program.shape == Shape::Player && self.settings.pause == Some(true);
            program.paused |= rests && on.as_deref().is_some_and(went);
        }
        self.things.retain(|it| !went(&string(&it.key)));
        // Its socket stays.
        let sockets = SOCKETS.into_iter().filter(|it| it.0 == key);
        self.things.extend(sockets.map(socket));
        if played {
            self.output = self.next(Kind::Output);
            let mutes = match old.link {
                Link::Bluetooth => self.settings.mute_bluetooth,
                _ => self.settings.mute_unplugged,
            };
            if let (Some(true), Some(next)) = (mutes, self.output.clone()) {
                self.of(&next).muted = Some(true);
            }
        }
        if self.microphone.as_deref().is_some_and(went) {
            self.microphone = self.next(Kind::Microphone);
            if let Some(next) = self.microphone.clone() {
                self.of(&next).muted = Some(true);
            }
        }
        self.settle();
    }

    /// What follows from everything else: call quality, and where each program is heard.
    fn settle(&mut self) {
        let listens = self.things.iter().any(|it| it.listens);
        let microphone = self.microphone.as_deref().and_then(|it| self.find(it));
        let headset = microphone.and_then(|it| it.pair.as_ref().map(|it| string(it)));
        let headset = headset.filter(|_| listens && self.settings.calls == Some(true));
        let here: Vec<String> = (self.things.iter())
            .filter(|it| it.kind == Kind::Output)
            .map(|it| string(&it.key))
            .collect();
        for told in &mut self.things {
            let key = string(&told.key);
            let pair = told.pair.as_ref().map(|it| string(it));
            let call = headset.is_some() && (headset.as_deref() == Some(&key) || headset == pair);
            // Each quality has a level of its own, and the headset gives them both.
            let call = call && told.kind != Kind::Program;
            if call != told.call
                && let Some((_, other)) = self.others.iter_mut().find(|it| it.0 == key)
                && let Some(level) = &mut told.level
            {
                std::mem::swap(level, other);
            }
            told.call = call;
            if told.kind == Kind::Program {
                let goal = told.goal.as_ref().map(|it| string(&it.key));
                let goal = goal.filter(|it| here.contains(it));
                let at = goal.or_else(|| self.output.clone());
                told.at = at.filter(|_| told.plays).map(|it| letters(&it));
                let hears = self.microphone.as_deref().filter(|_| told.listens);
                told.hears = hears.map(letters);
            }
        }
    }

    /// Everything there is to know.
    pub(crate) fn told(&self) -> News {
        let used = |it: &&Told| {
            let key = Some(string(&it.key));
            key == self.output || key == self.microphone
        };
        let little = |it: &Told| Told {
            link: Link::Unknown,
            level: it.level.filter(|_| it.kind == Kind::Output),
            pair: None,
            ..it.clone()
        };
        let none = Settings {
            calls: None,
            pause: None,
            mute_bluetooth: None,
            mute_unplugged: None,
        };
        News::Told(State {
            things: match self.whole {
                true => self.things.clone(),
                false => self.things.iter().filter(used).map(little).collect(),
            },
            output: self.output.as_deref().map(letters),
            microphone: self.microphone.as_deref().map(letters),
            settings: if self.whole { self.settings } else { none },
            whole: self.whole,
        })
    }

    /// Does what was asked. `false` if it cannot.
    fn obey(&mut self, ask: &Ask) -> bool {
        let key = string(&ask.key);
        let about = self.things.iter().position(|it| string(&it.key) == key);
        let shut = |it: &mut Told| {
            if it.kind == Kind::Microphone {
                it.muted = Some(true);
            }
        };
        match (&ask.want, about) {
            (Want::Read, _) => {}
            (Want::Shut, _) => self.things.iter_mut().for_each(shut),
            (Want::Set(setting, on), _) => {
                let settings = &mut self.settings;
                *(match setting {
                    Setting::Calls => &mut settings.calls,
                    Setting::Pause => &mut settings.pause,
                    Setting::MuteBluetooth => &mut settings.mute_bluetooth,
                    Setting::MuteUnplugged => &mut settings.mute_unplugged,
                }) = Some(*on);
                let microphone = self.microphone.as_deref().and_then(|it| self.find(it));
                let is_headset = microphone.is_some_and(|it| it.pair.is_some());
                if *setting == Setting::Calls && !on && is_headset {
                    self.things.iter_mut().for_each(shut);
                    self.microphone = self.next(Kind::Microphone);
                }
            }
            (_, None) => return false,
            (Want::Level { to, muted }, Some(at)) => {
                self.things[at].level = Some(i64::from(*to));
                self.things[at].muted = muted.or(self.things[at].muted);
            }
            (Want::Step(by), Some(at)) => {
                let level = self.things[at].level.unwrap_or(0);
                self.things[at].level = Some((level + by).clamp(0, 100));
                self.things[at].muted = Some(false);
            }
            (Want::Mute(muted), Some(at)) => self.things[at].muted = Some(*muted),
            (Want::Open, Some(at)) => {
                if self.microphone != Some(key) {
                    return false;
                }
                self.things[at].muted = Some(false);
            }
            (Want::Use, Some(at)) if self.things[at].kind == Kind::Output => {
                self.output = Some(key);
            }
            (Want::Use, Some(at)) => {
                shut(&mut self.things[at]);
                if let Some(before) = self.microphone.replace(key)
                    && let Some(at) = self.things.iter().position(|it| string(&it.key) == before)
                {
                    shut(&mut self.things[at]);
                }
            }
            (Want::Send(to), Some(at)) => {
                let goal = match to {
                    None => None,
                    Some(to) => match self.things.iter().find(|it| it.key == *to) {
                        Some(output) => Some(Goal {
                            key: to.clone(),
                            name: output.name.clone(),
                        }),
                        None => return false,
                    },
                };
                self.things[at].goal = goal;
            }
        }
        self.settle();
        true
    }

    /// Does a program listen to the microphone in use, and is that open?
    fn is_heard(&self) -> bool {
        let microphone = self.microphone.as_deref().and_then(|it| self.find(it));
        self.whole
            && microphone.is_some_and(|it| it.muted == Some(false))
            && self.things.iter().any(|it| it.listens)
    }
}

impl Source for Pretend {
    fn ask(&mut self, now: u64, ask: Ask) {
        if self.reply.is_some() {
            self.works.push((now + takes(&ask.want), ask));
        }
    }

    fn utc(&self, now: u64) -> i64 {
        MORNING * 60_000 + now as i64
    }

    fn minute(&self, now: u64) -> u32 {
        (self.utc(now) / 60_000).rem_euclid(1440) as u32
    }

    fn open_bluetooth(&mut self, _: Text) -> bool {
        self.opens
    }

    fn due(&self) -> Option<u64> {
        let works = self.works.iter().map(|(due, _)| *due);
        works.chain(self.beats).min()
    }

    fn pass(&mut self, now: u64) -> Vec<News> {
        let works = std::mem::take(&mut self.works);
        let (due, later): (Vec<_>, Vec<_>) = works.into_iter().partition(|(due, _)| *due <= now);
        self.works = later;
        let mut news = Vec::new();
        for (_, ask) in due {
            let done = self.reply == Some(Reply::Done) && self.obey(&ask);
            if done {
                news.push(self.told());
            }
            news.push(News::Answer {
                ask: ask.number,
                reply: match self.reply {
                    Some(Reply::Unknown) => Reply::Unknown,
                    _ if done => Reply::Done,
                    _ => Reply::Refused,
                },
            });
        }
        self.beats = match (self.is_heard(), self.beats) {
            (false, _) => None,
            (true, Some(at)) if at > now => Some(at),
            (true, _) => {
                // Louder and quieter, as speech is.
                let share = 14 + (now / HEARS * 37 % 50) as u32;
                news.push(News::Heard(share));
                Some(now + HEARS)
            }
        };
        news
    }
}
