//! What the core tells, in words.

use audio_core::gate::Gate;
use audio_core::model::{Doing, Errand, Goes, Model, NOBODY, Thing, Went};
use audio_core::news::Turn;
use audio_core::seam::{Kind, Link, Setting, ThingId};
use audio_core::show::{Bottom, Why, Word};
use audio_core::twin::{Taken, Twin};
use audio_core::wish::Wish;
use frame::words::Words;
use kit::because;
use kit::reason::{Because, Name, Reason};
use kit_core::core::say::Tone;
use kit_core::desk::words::{letters, string};

use crate::panel::SETTINGS;

/// The name of a setting.
pub fn setting(setting: Setting) -> &'static str {
    match setting {
        Setting::Calls => "Call quality for earbuds",
        Setting::Pause => "Pause when output goes",
        Setting::MuteBluetooth => "Mute when Bluetooth goes",
        Setting::MuteUnplugged => "Mute when unplugged",
    }
}

/// The heading over things of this kind, of which there are so many.
pub fn heading(kind: Kind, count: usize) -> &'static str {
    match kind {
        Kind::Output => "Outputs",
        Kind::Microphone if count == 1 => "Microphone",
        Kind::Microphone => "Microphones",
        Kind::Program => "Programs",
    }
}

/// What the panel calls its own parts, beside the headings and the settings. A device or a
/// program can be called so too.
const PARTS: [&str; 8] = [
    "Sound",
    "General",
    "Messages",
    "Follows",
    "Search sound",
    "Sound settings",
    "Read the devices again",
    "Show empty sockets",
];

/// The names that no thing has for itself: `audio.name.own`.
pub fn taken(words: &Words) -> Vec<Taken> {
    let taken = |name: &str, over| Taken {
        name: letters(&words.say(name)),
        over,
    };
    let headings = [
        (Kind::Output, 2),
        (Kind::Microphone, 1),
        (Kind::Microphone, 2),
        (Kind::Program, 2),
    ];
    let headings = headings.map(|(kind, count)| taken(heading(kind, count), Some(kind)));
    let settings = SETTINGS.map(|(_, it)| setting(it));
    let parts = PARTS.into_iter().chain(settings);
    headings
        .into_iter()
        .chain(parts.map(|it| taken(it, None)))
        .collect()
}

/// How something is connected.
pub fn link(link: Link) -> &'static str {
    match link {
        Link::Unknown => "",
        Link::BuiltIn => "Built in",
        Link::Bluetooth => "Bluetooth",
        Link::Socket => "Socket",
        Link::Display => "HDMI or DisplayPort",
        Link::Usb => "USB",
    }
}

/// What somebody hears of the microphone they listen to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hears {
    /// Everything.
    You,
    /// Perhaps something.
    Maybe,
    /// Nothing: it is shut, at 0%, or there is none.
    Nothing,
}

/// The panel's words and its record, which is all a sentence needs.
#[derive(Clone, Copy)]
pub struct Voice<'a> {
    pub words: &'a Words,
    pub model: &'a Model,
}

impl Voice<'_> {
    fn say(&self, text: &str) -> String {
        self.words.say(text)
    }

    fn because(&self, because: Because) -> Reason {
        self.words.because(because, [])
    }

    fn because_of<const NAMES: usize>(
        &self,
        because: Because<NAMES>,
        names: [&dyn Name; NAMES],
    ) -> Reason {
        self.words.because(because, names)
    }

    fn fill(&self, sentence: &str, parts: &[&str]) -> String {
        self.words.fill(sentence, parts)
    }

    /// The name of a thing, and what tells it from another one of that name.
    pub fn name(&self, id: ThingId) -> String {
        let Some(thing) = self.model.thing(id) else {
            return String::new();
        };
        let name = string(&thing.told.name);
        match self.apart(thing) {
            apart if apart.is_empty() => name,
            apart => format!("{name}, {apart}"),
        }
    }

    /// What tells a thing from others of its name. Empty if there are none.
    pub fn apart(&self, thing: &Thing) -> String {
        match thing.twin {
            Twin::Alone => String::new(),
            Twin::Kind => self.say(match thing.told.kind {
                Kind::Output => "Output",
                Kind::Microphone => "Microphone",
                Kind::Program => "Program",
            }),
            Twin::Link => self.say(link(thing.told.link)),
            Twin::Full => string(&thing.told.full),
            // With a word, because a heading is told with how many stand under it.
            Twin::Number(number) => self.fill("No. {}", &[&number.to_string()]),
        }
    }

    /// The name of the output in use.
    fn output(&self) -> String {
        self.model
            .output
            .map(|it| self.name(it))
            .unwrap_or_default()
    }

    /// These programs do something: "A", "A and B", or "3 programs". The sentence is the
    /// one for one of them, or the one for several.
    fn many(&self, all: &[ThingId], one: &str, more: &str) -> String {
        let (sentence, who) = match all {
            [] => return String::new(),
            [only] => (one, self.name(*only)),
            [a, b] => (
                more,
                self.fill("{} and {}", &[&self.name(*a), &self.name(*b)]),
            ),
            _ => (more, self.fill("{} programs", &[&all.len().to_string()])),
        };
        self.fill(sentence, &[&who])
    }

    /// Is there a microphone that is not an empty socket?
    fn has_microphone(&self) -> bool {
        let mut things = self.model.things.iter().map(|it| &it.told);
        things.any(|it| it.kind == Kind::Microphone && !it.empty)
    }

    /// What is heard of a microphone.
    pub fn hears(&self, microphone: Option<ThingId>) -> Hears {
        let Some(id) = microphone else {
            return Hears::Nothing;
        };
        match self.model.gate(id) {
            Gate::Unsure => Hears::Maybe,
            Gate::Open if self.model.level(id) != Some(0) => Hears::You,
            _ => Hears::Nothing,
        }
    }

    /// What a program hears. Its microphone may have no row, and then nobody knows.
    pub fn heard_by(&self, thing: &Thing) -> Hears {
        match self.model.hears(thing) {
            None if thing.told.hears.is_some() => Hears::Maybe,
            microphone => self.hears(microphone),
        }
    }

    // ---- What a thing does ----

    /// The sentence about the chosen thing.
    pub fn rest(&self) -> String {
        let Some(thing) = self.model.this() else {
            return self.say("No device and no program");
        };
        match thing.told.kind {
            Kind::Output => self.output_rests(thing),
            Kind::Microphone => self.microphone_rests(thing),
            Kind::Program => self.program_rests(thing),
        }
    }

    fn output_rests(&self, thing: &Thing) -> String {
        let model = self.model;
        let id = thing.id;
        let muted = thing.told.muted == Some(true);
        let keeps = |known: &str, not: &str| match model.level(id) {
            Some(level) => self.fill(known, &[&level.to_string()]),
            None => self.say(not),
        };
        if !model.whole {
            return match muted {
                true => keeps("In use · muted, keeps {}%", "In use · muted"),
                false => self.say("In use"),
            };
        }
        let plays = model.playing_on(id);
        if let Some(says) = self.empty_rests(thing) {
            return says;
        }
        if !model.is_used(id) {
            let moves = model.would_move(id);
            return if !moves.is_empty() {
                self.many(&moves, "{} moves here", "{} move here")
            } else if !plays.is_empty() {
                self.many(&plays, "{} stays here", "{} stay here")
            } else {
                self.say("Not in use")
            };
        }
        if thing.told.call {
            let ears = model.pair(thing).map(|it| model.listening_to(it));
            let ears = ears.unwrap_or_default();
            let listens = self.many(&ears, "{} listens", "{} listen");
            return [self.say("Call quality"), listens]
                .into_iter()
                .filter(|it| !it.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
        }
        if muted {
            let keeps = keeps("Muted, keeps {}%", "Muted");
            if plays.is_empty() {
                return keeps;
            }
            let still = self.many(&plays, "{} still plays", "{} still play");
            return format!("{keeps} · {still}");
        }
        if plays.is_empty() {
            return self.say("In use · nothing plays");
        }
        self.many(&plays, "{} plays here", "{} play here")
    }

    /// The same of an empty socket.
    fn empty_rests(&self, thing: &Thing) -> Option<String> {
        thing.told.empty.then(|| {
            self.say(match self.model.is_used(thing.id) {
                true => "In use · the socket says that it is empty",
                false => "The socket says that it is empty",
            })
        })
    }

    fn microphone_rests(&self, thing: &Thing) -> String {
        let model = self.model;
        let id = thing.id;
        let gate = model.gate(id);
        if gate == Gate::Unsure {
            return self.say("Not known whether it is open");
        }
        let open = gate == Gate::Open;
        if let Some(says) = self.empty_rests(thing).filter(|_| !open) {
            return says;
        }
        if !model.whole {
            return self.say(if open {
                "Microphone open"
            } else {
                "Microphone shut"
            });
        }
        let ears = model.listening_to(id);
        if !model.is_used(id) {
            if open {
                return self.say("Open, though not in use");
            }
            let Some(headset) = model.pair(thing) else {
                return self.say("Not in use · starts shut");
            };
            if model.settings.calls == Some(false) {
                return self.say("Call quality is off in the settings");
            }
            let sentence = if model.listeners().is_empty() {
                "{} drops to call quality in calls · starts shut"
            } else {
                "{} drops to call quality at once · starts shut"
            };
            return self.fill(sentence, &[&self.name(headset)]);
        }
        match self.hears(Some(id)) {
            Hears::You if ears.is_empty() => self.say("Open · nobody listens"),
            Hears::You => {
                let hears = self.many(&ears, "{} hears you", "{} hear you");
                match thing.told.call {
                    true => format!("{hears} · {}", self.say("call quality")),
                    false => hears,
                }
            }
            _ if open && ears.is_empty() => self.say("Open at 0% · nobody listens"),
            _ if open => {
                let nothing = self.many(&ears, "{} hears nothing", "{} hear nothing");
                format!("{} · {nothing}", self.say("Open at 0%"))
            }
            _ if ears.is_empty() => self.say("Shut · nobody listens"),
            _ => self.many(
                &ears,
                "{} listens, hears nothing",
                "{} listen, hear nothing",
            ),
        }
    }

    fn program_rests(&self, thing: &Thing) -> String {
        let mut parts = Vec::new();
        if thing.told.plays {
            if thing.told.paused {
                parts.push(self.say("Paused"));
            } else if thing.told.muted == Some(true) {
                parts.push(self.say("Muted"));
            }
            let first = parts.is_empty();
            parts.push(self.goes(thing, first));
        }
        if thing.told.listens {
            parts.push(match self.heard_by(thing) {
                _ if parts.is_empty() => self.listens(thing),
                Hears::You => self.say("hears you"),
                Hears::Maybe => self.say("may hear you"),
                Hears::Nothing => self.say("hears nothing"),
            });
        }
        if parts.is_empty() {
            parts.push(self.say("Neither plays nor listens"));
        }
        parts.join(" · ")
    }

    /// What a program that listens hears.
    pub fn listens(&self, thing: &Thing) -> String {
        self.say(match self.heard_by(thing) {
            Hears::You => "Hears you",
            Hears::Maybe => "May hear you",
            Hears::Nothing => "Listens, hears nothing",
        })
    }

    /// Where a program goes. `first`: this begins the sentence.
    pub fn goes(&self, thing: &Thing, first: bool) -> String {
        let model = self.model;
        let (sentence, name) = match model.goes(thing) {
            Goes::Follows if model.output.is_none() => ("no output", String::new()),
            Goes::Follows => ("follows {}", self.output()),
            Goes::To(id) => ("stays on {}", self.name(id)),
            Goes::Away => {
                let goal = thing.told.goal.as_ref();
                let name = goal.map_or_else(String::new, |it| string(&it.name));
                let Some(at) = model.place(thing) else {
                    let waits = if first {
                        "Waits for {}"
                    } else {
                        "waits for {}"
                    };
                    return self.fill(waits, &[&name]);
                };
                let sentence = if first {
                    "On {} · waits for {}"
                } else {
                    "on {} · waits for {}"
                };
                return self.fill(sentence, &[&self.name(at), &name]);
            }
        };
        let sentence = match (sentence, first) {
            ("no output", true) => "No output",
            ("follows {}", true) => "Follows {}",
            ("stays on {}", true) => "Stays on {}",
            (other, _) => other,
        };
        self.fill(sentence, &[&name])
    }

    // ---- The line at the bottom ----

    /// What the line at the bottom says while nothing has just happened.
    pub fn bottom(&self, bottom: Bottom) -> String {
        let model = self.model;
        match bottom {
            Bottom::New => self.say("Asking for your audio devices"),
            Bottom::Down => self.say("Audio service unavailable"),
            Bottom::Errand => match &model.errand {
                Some(errand) => self.errand(errand).text().to_string(),
                None => String::new(),
            },
            Bottom::Turning(open) => match model.turning {
                Some(turning) if turning.count > 1 && !open => self.say("Shutting all microphones"),
                Some(turning) if turning.id == NOBODY => self.say("Shutting the microphone"),
                Some(turning) if open => self.fill("Opening {}", &[&self.name(turning.id)]),
                Some(turning) => self.fill("Shutting {}", &[&self.name(turning.id)]),
                None => String::new(),
            },
            Bottom::Reading => self.say("Reading audio devices"),
            Bottom::Asking(level) => self.fill("Asking for {}%", &[&level.to_string()]),
            Bottom::UnsureGate(_) => self.say("Not confirmed · microphone may be open"),
            Bottom::UnsureLevel(id, Some(level)) => {
                let parts = [self.name(id), level.to_string()];
                self.fill("Not confirmed · {} was {}%", &[&parts[0], &parts[1]])
            }
            Bottom::UnsureLevel(id, None) => {
                self.fill("Level of {} not confirmed", &[&self.name(id)])
            }
            Bottom::NoOutput => self.say("No output · nothing can be heard"),
            Bottom::Went => match &model.went {
                Some(went) => self.went(went).text().to_string(),
                None => String::new(),
            },
            Bottom::Empty | Bottom::Rest => self.rest(),
        }
    }

    /// Something went, and what followed. It is also why a press does nothing for a moment.
    pub fn went(&self, went: &Went) -> Reason {
        let model = self.model;
        let on_microphone = model
            .this()
            .is_some_and(|it| it.told.kind == Kind::Microphone);
        let gone = string(&went.name);
        let plain = |because| self.because_of(because, [&gone]);
        let with = |because, id| self.because_of(because, [&gone, &self.name(id)]);
        if went.microphone && (on_microphone || !went.output) {
            return match model.microphone {
                None => plain(because!("{} went · no microphone")),
                Some(id) => match model.gate(id) {
                    Gate::Open => with(because!("{} went · {} is open"), id),
                    Gate::Shut => with(because!("{} went · {} is shut"), id),
                    Gate::Unsure => with(because!("{} went · {} may be open"), id),
                },
            };
        }
        if went.output {
            return match model.output {
                None => plain(because!("{} went · no output")),
                Some(id) if model.muted(id) == Some(true) => {
                    with(because!("{} went · sound on {}, muted"), id)
                }
                Some(id) => with(because!("{} went · sound on {}"), id),
            };
        }
        if let Some(first) = went.programs.first().and_then(|it| model.thing(*it)) {
            let here = |it: &&ThingId| model.thing(**it).is_some();
            let all: Vec<_> = went.programs.iter().filter(here).copied().collect();
            return self.went_from(&gone, first, &all);
        }
        match model.output {
            _ if !went.half => plain(because!("{} went · nothing changed")),
            Some(_) => self.because_of(
                because!("{} went · sound stays on {}"),
                [&gone, &self.output()],
            ),
            None => plain(because!("{} went · no output")),
        }
    }

    /// The same of something that only these programs were on. `first` speaks for all.
    fn went_from(&self, gone: &str, first: &Thing, all: &[ThingId]) -> Reason {
        let names: Vec<String> = all.iter().map(|id| self.name(*id)).collect();
        let count = all.len().to_string();
        let at = self.model.place(first).map(|id| self.name(id));
        match (names.as_slice(), at) {
            ([a], _) if first.told.paused => {
                self.because_of(because!("{} went · {} paused"), [&gone, a])
            }
            ([a, b], _) if first.told.paused => {
                self.because_of(because!("{} went · {} and {} paused"), [&gone, a, b])
            }
            _ if first.told.paused => {
                self.because_of(because!("{} went · {} programs paused"), [&gone, &count])
            }
            ([a], None) => self.because_of(because!("{} went · {} plays nowhere"), [&gone, a]),
            ([a, b], None) => {
                self.because_of(because!("{} went · {} and {} play nowhere"), [&gone, a, b])
            }
            (_, None) => {
                let programs = because!("{} went · {} programs play nowhere");
                self.because_of(programs, [&gone, &count])
            }
            ([a], Some(at)) => {
                self.because_of(because!("{} went · {} plays on {}"), [&gone, a, &at])
            }
            ([a, b], Some(at)) => {
                let both = because!("{} went · {} and {} play on {}");
                self.because_of(both, [&gone, a, b, &at])
            }
            (_, Some(at)) => {
                let programs = because!("{} went · {} programs play on {}");
                self.because_of(programs, [&gone, &count, &at])
            }
        }
    }

    /// What is under way. It is also why something else has to wait.
    fn errand(&self, errand: &Errand) -> Reason {
        let (name, to) = (string(&errand.name), string(&errand.to));
        let of = |because| self.because_of(because, [&name]);
        match errand.doing {
            Doing::Using(id) | Doing::Music(id) => of(match self.model.kind(id) {
                Some(Kind::Microphone) => because!("Listening with {}"),
                _ => because!("Moving sound to {}"),
            }),
            Doing::Sending(_, Goes::Follows) => of(because!("{} will follow your sound")),
            Doing::Sending(..) => self.because_of(because!("Sending {} to {}"), [&name, &to]),
            Doing::Muting(_, true) => of(because!("Muting {}")),
            Doing::Muting(_, false) => of(because!("Sound on for {}")),
            Doing::Setting(which, _) => {
                self.because_of(because!("Saving · {}"), [&self.say(setting(which))])
            }
        }
    }

    // ---- What is said once ----

    /// Everything that a turn has to say.
    pub fn turn(&self, turn: &Turn) -> Vec<(String, Tone)> {
        turn.says.iter().map(|word| self.word(word)).collect()
    }

    /// Something to say, and how it sounds.
    fn word(&self, word: &Word) -> (String, Tone) {
        let name = |name: &audio_core::text::Text| string(name);
        let good = |text| (text, Tone::Ok);
        let bad = |text| (text, Tone::Warn);
        let plain = |text| (text, Tone::Plain);
        let with = |sentence: &str, of: &audio_core::text::Text| self.fill(sentence, &[&name(of)]);
        match word {
            Word::Why(why) => (self.why(*why).text().to_string(), Tone::Why),
            Word::Gone => bad(self.say("Audio service unavailable")),
            Word::Back => good(self.say("Sound service is back")),
            Word::Read => good(self.say("Audio devices read")),
            Word::NotRead => bad(self.say("Audio devices not read · no answer")),
            Word::LevelIs {
                name: of,
                level,
                muted,
                gate,
                again,
            } => {
                let text = self.fill("{} {}%", &[&name(of), &level.to_string()]);
                let and = |more: &'static str| format!("{text} · {}", self.say(more));
                match gate {
                    Some(Gate::Shut) => good(and("still shut")),
                    Some(Gate::Unsure) => bad(and("may be open")),
                    _ if *muted => good(and("muted")),
                    _ if *again => good(and("sounds again")),
                    _ => good(text),
                }
            }
            Word::LevelRefused(of, Some(level)) => {
                bad(self.fill("Not done · {} is {}%", &[&name(of), &level.to_string()]))
            }
            Word::LevelRefused(of, None) => bad(with("Level of {} not changed", of)),
            Word::LevelDropped(level, why) => {
                let level = self.fill("{}% not set", &[&level.to_string()]);
                bad(format!("{level} · {}", self.why(*why).text()))
            }
            Word::LevelUnsure(of, level) => {
                bad(self.fill("{} {}% was not confirmed", &[&name(of), &level.to_string()]))
            }
            Word::MutedElsewhere(of) => {
                let sentence = "{} muted elsewhere · take hold again to change it";
                (with(sentence, of), Tone::Why)
            }
            Word::LevelElsewhere { name: of, level } => {
                let sentence = "{} set to {}% elsewhere · take hold again to change it";
                let text = self.fill(sentence, &[&name(of), &level.to_string()]);
                (text, Tone::Why)
            }
            Word::Opened(of, 0) => good(with("{} open", of)),
            Word::Opened(of, _) => {
                let ears = self.model.microphone.map(|it| self.model.listening_to(it));
                let hears = self.many(&ears.unwrap_or_default(), "{} hears you", "{} hear you");
                good(format!("{} · {hears}", with("{} open", of)))
            }
            Word::Shut(_, count) if *count > 1 => {
                good(self.fill("All {} microphones shut", &[&count.to_string()]))
            }
            Word::Shut(of, _) if of.is_empty() => good(self.say("Microphone shut")),
            Word::Shut(of, _) => good(with("{} shut", of)),
            Word::NothingOpened => bad(self.say("Nothing opened")),
            Word::GateRefused(of, true) => bad(with("{} not opened", of)),
            Word::GateRefused(of, false) if of.is_empty() => bad(self.say("Microphone not shut")),
            Word::GateRefused(of, false) => bad(with("{} not shut", of)),
            Word::GateUnsure(of, true) => bad(with("Opening {} was not confirmed", of)),
            Word::GateUnsure(_, false) => bad(self.say("Not confirmed · microphone may be open")),
            Word::GateIs(of, true) => bad(with("{} is open", of)),
            Word::GateIs(of, false) => good(with("{} is shut", of)),
            Word::OpenedElsewhere(of) => bad(with("{} opened elsewhere", of)),
            Word::ShutElsewhere(of) => plain(with("{} shut elsewhere", of)),
            Word::SoundOn {
                name: of,
                level,
                muted,
            } => good(match (muted, level) {
                (true, _) => with("Sound on {} · muted", of),
                (_, Some(level)) => {
                    self.fill("Sound on {} · {}%", &[&name(of), &level.to_string()])
                }
                _ => with("Sound on {}", of),
            }),
            Word::ListensWith {
                name: of,
                open,
                call,
            } => {
                let text = with(
                    if *open {
                        "{} in use · open"
                    } else {
                        "{} in use · shut"
                    },
                    of,
                );
                good(match call {
                    true => format!("{text} · {}", self.say("call quality")),
                    false => text,
                })
            }
            Word::MusicBack(open) => good(self.say(if *open {
                "Music quality back · microphone open"
            } else {
                "Music quality back · microphone shut"
            })),
            Word::Muted {
                name: of,
                muted: true,
                ..
            } => good(with("{} muted", of)),
            Word::Muted {
                name: of,
                level: Some(level),
                ..
            } => good(self.fill("{} sounds again · {}%", &[&name(of), &level.to_string()])),
            Word::Muted { name: of, .. } => good(with("{} sounds again", of)),
            Word::Sent {
                name: of,
                to,
                follows,
            } => {
                let sentence = match (follows, to.is_empty()) {
                    (true, true) => "{} follows your sound",
                    (true, false) => "{} follows {}",
                    _ => "{} stays on {}",
                };
                good(self.fill(sentence, &[&name(of), &name(to)]))
            }
            Word::Setting(which, on) => {
                let on = self.say(if *on { "on" } else { "off" });
                good(format!("{} {on}", self.say(setting(*which))))
            }
            Word::Sockets(true) => plain(self.say("Empty sockets are listed")),
            Word::Sockets(false) => plain(self.say("Empty sockets are not listed")),
            Word::NotDone(doing, of, to) => bad(self.not_done(*doing, &name(of), &name(to), false)),
            Word::NoAnswer(doing, of, to) => bad(self.not_done(*doing, &name(of), &name(to), true)),
            Word::Came(of, true) => plain(with("{} is here · its microphone is shut", of)),
            Word::Came(of, false) => plain(with("{} is here", of)),
            Word::BringsCalls(of, true) => (with("{} drops to call quality then", of), Tone::Why),
            Word::BringsCalls(of, false) => (
                with("{} drops to call quality in calls then", of),
                Tone::Why,
            ),
        }
    }

    /// Something was refused, or nobody knows whether it was done.
    fn not_done(&self, doing: Doing, name: &str, to: &str, unsure: bool) -> String {
        let what = match doing {
            Doing::Using(_) | Doing::Music(_) => self.fill("Not using {}", &[name]),
            Doing::Sending(_, Goes::Follows) => self.fill("{} does not follow", &[name]),
            Doing::Sending(..) => self.fill("{} not sent to {}", &[name, to]),
            Doing::Muting(_, true) => self.fill("{} not muted", &[name]),
            Doing::Muting(_, false) => self.fill("{} still muted", &[name]),
            Doing::Setting(which, _) => self.fill("Not saved · {}", &[&self.say(setting(which))]),
        };
        let why = self.say(if unsure { "no answer" } else { "refused" });
        format!("{what} · {why}")
    }

    /// Why something cannot be done.
    pub fn why(&self, why: Why) -> Reason {
        let model = self.model;
        self.because(match why {
            Why::Down => because!("The sound service does not answer"),
            Why::Nothing => because!("Nothing is selected"),
            Why::Reading => because!("Reading already"),
            Why::Busy => match &model.errand {
                Some(errand) => {
                    return self.words.within(self.errand(errand), because!("{}: wait"));
                }
                None => because!("Wait a moment"),
            },
            Why::Turning => because!("Wait: a microphone is opening or shutting"),
            Why::Shutting => because!("Shutting already"),
            Why::InUse => because!("In use already"),
            Why::NotYet => because!("The service does not pass this on yet"),
            Why::EmptySocket => because!("Nothing is plugged in there"),
            Why::Ahead => because!("The sound service has not caught up yet"),
            Why::OnlySteps => because!("The service only knows steps: use the arrows"),
            Why::IsProgram => because!("A program: Alt E sends it"),
            Why::IsMicrophone => because!("A microphone: Alt W"),
            Why::NotBluetooth => because!("Not a Bluetooth device"),
            Why::ProgramNoBluetooth => because!("A program, no Bluetooth"),
            Why::OnlyPrograms => because!("Only programs are sent"),
            Why::OnlyListens => because!("It only listens, and plays nothing"),
            Why::NoOutput => because!("No output is here"),
            Why::NoMicrophone if self.has_microphone() => {
                because!("Call quality is off in the settings")
            }
            Why::NoMicrophone => because!("No microphone here"),
            Why::CallsOff => because!("Call quality is off in the settings"),
            Why::NoLevel => because!("No level known"),
            Why::NoMicrophoneLevel => because!("The service gives no level for it"),
            Why::MuteUnknown => because!("Not known whether it is muted"),
            Why::Unsure => because!("Not confirmed: check it first, Alt K"),
            Why::AtNothing => because!("At 0% already"),
            Why::AtMost => because!("As loud as it goes"),
            Why::NoCall => because!("Nothing is in call quality"),
            Why::NoOther => because!("No other microphone here"),
            Why::NothingUnsure => because!("Nothing waits for an answer"),
            Why::Same => because!("It is so already"),
            Why::JustChanged => match &model.went {
                Some(went) => return self.went(went),
                None => because!("Changed just now: press again"),
            },
            Why::ShutJustNow => because!("Shut a moment ago · press again to open"),
            Why::MutedJustNow => because!("Muted elsewhere just now · press again"),
        })
    }

    // ---- What the commands are called ----

    /// What the switch over the list does.
    pub fn gate(&self) -> String {
        let model = self.model;
        let open = model.gates(Gate::Open);
        let count = model.count_open();
        match (model.is_open(), open.as_slice(), model.microphone) {
            (None, ..) if model.why(Wish::Gate).is_some() => self.say("Microphone not known"),
            (None, ..) => self.say("It may be open: shut the microphone"),
            (_, [only], _) if count == 1 => self.fill("Shut {}", &[&self.name(*only)]),
            _ if count == 1 => self.say("Shut the microphone"),
            _ if count > 0 => self.fill("Shut all {} microphones", &[&count.to_string()]),
            (_, _, Some(id)) => self.fill("Open {}", &[&self.name(id)]),
            _ => self.say("No microphone to use"),
        }
    }

    /// What the way back to music quality does.
    pub fn music(&self) -> String {
        let other = self.model.in_call();
        let other = other.and_then(|headset| self.model.other_microphone(headset));
        match other {
            Some(id) => self.fill(
                "Music quality back: listen with {}, shut",
                &[&self.name(id)],
            ),
            None => self.say("Music quality back"),
        }
    }

    // ---- The help of the fields ----

    /// The help of the waves. `held`: the level is in the hand.
    pub fn level_help(&self, held: bool) -> String {
        let model = self.model;
        let Some(thing) = model.this() else {
            return String::new();
        };
        let microphone = thing.told.kind == Kind::Microphone;
        let heard = model.is_heard(thing.id);
        let muted = thing.told.muted == Some(true);
        if let (true, Some(hand)) = (held, &model.hand) {
            if let Some(typed) = hand.typed {
                let clicks = match model.is_pulled() {
                    true => hand.press.is_some() && !hand.clicked && !hand.keyed,
                    false => hand.clicked,
                };
                let sentence = match (model.is_leap(), model.is_pulled() && !hand.keyed) {
                    (true, _) if clicks => "Much louder · Enter or click again sets {}%",
                    (true, true) => "Much louder · let go to set {}%",
                    (true, false) => "Much louder · Enter sets {}%",
                    (false, true) => "Let go to set {}%",
                    (false, false) => "Enter sets {}%",
                };
                return self.fill(sentence, &[&typed.to_string()]);
            }
            if hand.level != hand.was {
                let was = hand.was.to_string();
                return match microphone || (model.whole && !heard) {
                    true => self.fill("Was {}%", &[&was]),
                    false => self.fill("Heard at once · was {}%", &[&was]),
                };
            }
        }
        self.say(match () {
            () if microphone => "How well it hears · or type it",
            () if muted => "Moving it ends the mute",
            () if !model.whole => "Steps of 5%, with Shift 1%",
            () if heard => "Heard at once · or type it",
            () => "Nothing plays · or type it",
        })
    }

    /// The help of the programs beside a device.
    pub fn plays_help(&self) -> String {
        let microphone = self
            .model
            .this()
            .is_some_and(|it| it.told.kind == Kind::Microphone);
        match self.model.look {
            Some(id) => self.fill("Enter goes to {}", &[&self.name(id)]),
            None if microphone => self.say("Who listens"),
            None => self.say("What plays, and where"),
        }
    }

    /// The help of the places a program can go to.
    pub fn route_help(&self) -> String {
        let Some(thing) = self.model.this() else {
            return String::new();
        };
        match self.model.aim {
            Some(aim) if aim != self.model.goes(thing) => match aim {
                Goes::To(id) => self.fill("Stays on {} then", &[&self.name(id)]),
                _ if self.model.output.is_none() => self.say("Follows your sound"),
                _ => self.fill("Follows your sound, {} now", &[&self.output()]),
            },
            _ => self.goes(thing, true),
        }
    }

    // ---- What is under the pointer ----

    /// A program on the picture of a device.
    pub fn beside(&self, id: ThingId) -> String {
        let model = self.model;
        let (Some(chosen), Some(thing)) = (model.this(), model.thing(id)) else {
            return String::new();
        };
        let name = self.name(id);
        if chosen.told.kind == Kind::Microphone {
            let at = model.hears(thing);
            if at != Some(chosen.id) {
                return match at {
                    Some(at) => self.fill("{} listens to {}", &[&name, &self.name(at)]),
                    None if self.heard_by(thing) == Hears::Maybe => {
                        self.fill("{} may hear you", &[&name])
                    }
                    None => self.fill("{} has no microphone", &[&name]),
                };
            }
            let sentence = match self.hears(at) {
                Hears::You => "{} hears you",
                Hears::Maybe => "{} may hear you",
                Hears::Nothing => "{} listens and hears nothing",
            };
            return self.fill(sentence, &[&name]);
        }
        let at = model.place(thing);
        if at == Some(chosen.id) {
            return match model.level(id) {
                _ if thing.told.paused => self.fill("{} is paused here", &[&name]),
                _ if thing.told.muted == Some(true) => self.fill("{} is muted here", &[&name]),
                Some(level) => self.fill("{} plays here at {}%", &[&name, &level.to_string()]),
                None => self.fill("{} plays here", &[&name]),
            };
        }
        if model.would_move(chosen.id).contains(&id) {
            return self.fill("{} would move here", &[&name]);
        }
        match (model.goes(thing), at) {
            (Goes::To(to), _) => self.fill("{} stays on {}", &[&name, &self.name(to)]),
            (_, Some(at)) => self.fill("{} plays on {}", &[&name, &self.name(at)]),
            (_, None) => self.fill("{} has no output", &[&name]),
        }
    }

    /// A place that the chosen program can go to.
    pub fn goal(&self, goal: Goes) -> String {
        let model = self.model;
        let Some(thing) = model.this() else {
            return String::new();
        };
        let name = self.name(thing.id);
        let now = model.goes(thing);
        match goal {
            Goes::Follows => self.fill("{} goes where your sound goes", &[&name]),
            Goes::Away => {
                let goal = thing.told.goal.as_ref();
                let there = goal.map_or_else(String::new, |it| string(&it.name));
                self.fill("{} is not here", &[&there])
            }
            Goes::To(id) if goal == now => self.fill("{} stays on {}", &[&name, &self.name(id)]),
            Goes::To(id) if now == Goes::Away && model.place(thing) == Some(id) => {
                self.fill("{} plays on {} now", &[&name, &self.name(id)])
            }
            Goes::To(id) => self.fill("Keep {} on {}", &[&name, &self.name(id)]),
        }
    }
}
