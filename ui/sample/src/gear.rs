//! The panel with a list: things that make sound, ring or type, and may be joined
//! to this computer. Here is its record and what the engine asks of it; how it
//! looks is in [`face`].

mod face;
mod hours;

use frame::parts::*;
use frame::words::{Instead, Words};
use kit::because;
use kit::reason::{Because, Reason};
use kit::tokens::Hue;
use kit::{Art, Sign};
use kit_core::core::engine::Engine;
use kit_core::core::field::{Failed, Field, Layout, Value, Zone};
use kit_core::core::find::{Row, all_find};
use kit_core::core::ids::{FieldId, KindId, Label, OptionId, RowId, StateId};
use kit_core::core::input::{Act, Effect};
use kit_core::core::say::{Say, Tone};
use kit_core::core::text::Text;
use kit_core::core::view::{
    Bar, Chord, Command, Countdown, Goto, Homes, Look, Panel, Place, Question, Role, SearchBox,
    Service, Shape, StateFacts, View,
};
use kit_core::desk::Host;
use kit_core::desk::words::{Texts, letters, string};

use crate::ids::*;
use hours::{CLOCK, clock};

/// How long joining a thing takes, in milliseconds.
const JOINS: u64 = 1300;
/// How long a look around takes.
const LOOKS: u64 = 2500;
/// The seconds in which a new manner must be kept.
const TRIAL: u32 = 15;

/// What a thing is: its picture and what that is called.
const KINDS: [(Art, &str); 8] = [
    (Art::Buds, "Pods"),
    (Art::Headphones, "Headset"),
    (Art::Speaker, "Box"),
    (Art::Phone, "Handset"),
    (Art::Keyboard, "Keys"),
    (Art::Mouse, "Pointer"),
    (Art::Laptop, "Computer"),
    (Art::Unknown, "Something"),
];
/// How a thing may sound.
const MANNERS: [(&str, Option<Sign>); 3] = [
    ("Free", None),
    ("Tunes", Some(Sign::Note)),
    ("Voices", Some(Sign::Call)),
];
/// What the list may show: everything, or one kind.
const SHOWN: [&str; 4] = ["All of it", "Own", "Noisy", "Handsets"];
const CODECS: [&str; 8] = ["Any", "K1", "K2", "Kx", "Kx fine", "Vast", "Thin 3", "Bard"];
const TONES: [&str; 10] = [
    "Even", "Deep", "Clear", "Talk", "Story", "Strings", "Pulse", "Swing", "Late", "Big",
];

/// A thing of the list.
#[derive(Clone)]
struct Thing {
    name: String,
    /// Its place in [`KINDS`].
    kind: u32,
    hue: Hue,
    sound: bool,
    phone: bool,
    mic: bool,
    /// How full it is.
    level: Option<i64>,
    /// How full its three parts are.
    parts: Option<[Option<i64>; 3]>,
    /// New files from it.
    news: i64,
    /// How far getting to know it has come, of three.
    step: Option<i64>,
    /// Seen before, not now.
    before: bool,
    away: bool,
    number: String,
    known: bool,
    joined: bool,
    shut_out: bool,
    gone: bool,
    /// It is being joined, or left.
    turning: Option<bool>,
    /// Its place in [`MANNERS`].
    manner: u32,
}

/// What the service does, and when it is done.
#[derive(Clone, Copy, PartialEq)]
enum Work {
    /// This thing is joined or left.
    Turn(usize),
    /// The look around ends.
    Look,
    /// The first look ends.
    Load,
}

/// The panel's record.
pub struct Gear {
    words: Words,
    things: Vec<Thing>,
    /// The chosen one.
    here: usize,
    /// Those that are picked, while several are.
    picks: Vec<usize>,
    many: bool,
    off: bool,
    down: bool,
    empty: bool,
    loading: bool,
    /// What the panel's own settings let be seen.
    show_shut_out: bool,
    show_before: bool,
    /// The manner of this thing could not be saved.
    failed: Option<usize>,
    /// The text is being written in the state "editing" only when that opens.
    begun: bool,
    /// The manner that is tried, and the one before it.
    trial: (u32, u32),
    /// The seconds that are left of a trial which began before the panel opened.
    left: Option<u32>,
    works: Vec<(u64, Work)>,
    now: u64,
    /// The state that was drawn last.
    state: StateId,
    /// The words of the search, as far as the panel needs them.
    asked: Vec<Text>,
    /// The kind the list shows, or 0.
    only: u32,
    rest: Label,
}

impl Texts for Gear {
    fn text(&self, label: Label) -> String {
        if label == self.rest {
            return self.at_rest();
        }
        self.words.text(label)
    }
    fn number(&self, format: u32, value: i64) -> Option<String> {
        (format == CLOCK).then(|| clock(value))
    }
    fn title(&self) -> String {
        self.words.say("Gear")
    }
}

impl Gear {
    /// The panel as it begins. `instead` has other words for its own.
    pub fn new(instead: Instead) -> Self {
        let mut words = Words::new(instead);
        let rest = words.keep("the sentence at rest".into());
        let mut things = Vec::new();
        let mut thing = |name: &str, kind, hue, number: &str, more: fn(&mut Thing)| {
            let mut thing = Thing {
                name: words.say(name),
                kind,
                hue,
                sound: hue == Hue::Steel,
                phone: hue == Hue::Teal,
                mic: false,
                level: None,
                parts: None,
                news: 0,
                step: None,
                before: false,
                away: false,
                number: words.say(number),
                known: false,
                joined: false,
                shut_out: false,
                gone: false,
                turning: None,
                manner: 0,
            };
            more(&mut thing);
            things.push(thing);
        };
        // The numbers are from the range that is kept for documents.
        thing("Moss", 0, Hue::Steel, "00:00:5E:00:53:01", |it| {
            (it.known, it.mic) = (true, true);
            it.level = Some(58);
            it.parts = Some([Some(64), None, Some(58)]);
        });
        thing("Fern", 1, Hue::Steel, "00:00:5E:00:53:02", |it| {
            (it.known, it.mic, it.joined) = (true, true, true);
        });
        thing("Reed TW-40", 0, Hue::Steel, "00:00:5E:00:53:03", |it| {
            (it.known, it.mic, it.away) = (true, true, true);
            it.level = Some(22);
            it.parts = Some([Some(41), Some(83), Some(22)]);
        });
        thing("Slate 3", 3, Hue::Teal, "00:00:5E:00:53:04", |it| {
            (it.known, it.mic) = (true, true);
            it.news = 2;
        });
        thing("Kettle 12", 2, Hue::Steel, "00:00:5E:00:53:05", |it| {
            it.step = Some(2);
        });
        let long = "Thistle Folding Keys for Travel";
        thing(long, 4, Hue::Sand, "00:00:5E:00:53:06", |it| {
            it.before = true;
        });
        let nameless = "00:00:5E:00:53:0B";
        thing(nameless, 7, Hue::Stone, nameless, |it| it.shut_out = true);
        let first = |name| words.number(name, -1);
        for (at, name) in ["left", "case", "right"].into_iter().enumerate() {
            let said = first(name);
            if let (true, Some(parts)) = (said >= 0, &mut things[0].parts) {
                parts[at] = Some(said);
            }
        }
        for (at, name) in [(0, "first level"), (2, "third level")] {
            things[at].level = things[at].level.map(|level| words.number(name, level));
        }
        Self {
            words,
            things,
            here: 0,
            picks: Vec::new(),
            many: false,
            off: false,
            down: false,
            empty: false,
            loading: false,
            show_shut_out: true,
            show_before: true,
            failed: None,
            begun: false,
            trial: (0, 2),
            left: None,
            works: Vec::new(),
            now: 0,
            state: MAIN,
            asked: Vec::new(),
            only: 0,
            rest,
        }
    }

    /// Sets the record for a scene.
    pub(crate) fn stage(&mut self, scene: &str) {
        match scene {
            "editing" => self.failed = Some(0),
            "several" => self.picks = vec![0, 2, 3],
            "form" => self.here = 4,
            "countdown" => self.left = Some(12),
            "loading" => self.loading = true,
            "empty" => self.empty = true,
            "down" => self.down = true,
            "off" => self.off = true,
            _ => {}
        }
    }

    /// The panel's fixed facts.
    pub fn facts(&mut self) -> Panel {
        let looks = Service {
            says: self.words.label("Looking around for more"),
            tone: Tone::Busy,
            goto: None,
        };
        let all = [
            MAIN, EDITING, SEVERAL, CONFIRM, FORM, COUNTDOWN, PREFS, LOADING, REFRESHING, STALE,
            EMPTY, NOTHING, DOWN, OFF, SHEET,
        ];
        let states = all.into_iter().map(|id| StateFacts {
            id,
            settings: id == PREFS,
            service: matches!(id, REFRESHING | STALE),
            laid_over: (id == REFRESHING).then_some(looks),
            alone: matches!(id, DOWN | OFF),
            stay: id == PREFS,
            any: false,
            in_search: id == NOTHING,
        });
        Panel {
            states: states.collect(),
            nothing: Some(NOTHING),
            refresh: Some(REFRESHING),
            log: None,
            log_tab: Some(MESSAGES),
            only: Some(ONLY),
            ranked: false,
            single: false,
            stays: false,
            hides: true,
            retry: 'r' as u32,
        }
    }

    fn it(&self) -> &Thing {
        &self.things[self.here]
    }

    fn live(&self) -> impl Iterator<Item = usize> {
        (0..self.things.len()).filter(|at| !self.things[*at].gone)
    }

    /// The state that shows the record as it is.
    fn home(&self) -> StateId {
        if self.off {
            OFF
        } else if self.down {
            DOWN
        } else if self.loading {
            LOADING
        } else if self.empty {
            EMPTY
        } else if self.many {
            SEVERAL
        } else {
            MAIN
        }
    }

    /// Why nothing can be done with a thing, while there is none.
    fn why_not(&self, state: StateId) -> Option<Because> {
        Some(match state {
            OFF => because!("The radio is off"),
            DOWN => because!("The radio service has stopped"),
            LOADING => because!("Still looking around"),
            EMPTY => because!("Nothing is here yet"),
            NOTHING => because!("Nothing was found"),
            _ => return None,
        })
    }

    /// The word for the state of a thing.
    fn word(&self, at: usize) -> &'static str {
        let it = &self.things[at];
        match it.turning {
            _ if it.shut_out => "Shut out",
            Some(true) => "Joining",
            Some(false) => "Leaving",
            None if it.joined => "Joined",
            None if it.known && it.away => "Far off",
            None if it.known => "Known",
            None if it.step.is_some() => "Meeting",
            None => "New",
        }
    }

    /// All there is to say about a thing.
    fn tip(&self, at: usize) -> String {
        let it = &self.things[at];
        let mut said = vec![self.words.say(self.word(at))];
        for (part, name) in it.parts.iter().flatten().zip(["Left", "Case", "Right"]) {
            if let Some(level) = part {
                said.push(
                    self.words
                        .fill("{} {}%", &[&self.words.say(name), &level.to_string()]),
                );
            }
        }
        if it.news > 0 && it.known {
            said.push(self.words.fill("{} new files", &[&it.news.to_string()]));
        }
        if let (Some(step), false) = (it.step, it.known) {
            said.push(self.words.fill("step {} of 3", &[&step.to_string()]));
        }
        said.join(" · ")
    }

    /// Which settings hide this thing.
    fn hidden_by(&self, at: usize) -> Vec<String> {
        let it = &self.things[at];
        let mut by = Vec::new();
        if self.only != 0 && !self.kinds(at).contains(&KindId(self.only)) {
            let kind = self.words.say(SHOWN[self.only as usize]);
            by.push(self.words.fill("Show: {}", &[&kind]));
        }
        if it.shut_out && !self.show_shut_out {
            by.push(self.words.say("Shut out ones, off"));
        }
        if it.before && !it.known && !self.show_before {
            by.push(self.words.say("Seen before, off"));
        }
        by
    }

    /// How many things the search finds that a setting hides, and which one.
    fn hidden(&self) -> Option<(usize, String)> {
        if self.asked.is_empty() {
            return None;
        }
        let found = self
            .live()
            .filter(|at| all_find(&self.row_of(*at), &self.asked));
        let by: Vec<_> = found
            .map(|at| self.hidden_by(at))
            .filter(|by| !by.is_empty())
            .collect();
        let mut names: Vec<_> = by.iter().flatten().cloned().collect();
        names.sort();
        names.dedup();
        match (by.len(), &names[..]) {
            (0, _) => None,
            (count, [one]) => Some((count, one.clone())),
            (count, _) => Some((count, self.words.say("the settings"))),
        }
    }

    /// The sentence while there is nothing else to say.
    fn at_rest(&self) -> String {
        match self.hidden() {
            Some((count, by)) => self
                .words
                .fill("{} hidden by {}", &[&count.to_string(), &by]),
            None => self.tip(self.here),
        }
    }

    // ---- What the engine is told ----

    fn kinds(&self, at: usize) -> Vec<KindId> {
        let it = &self.things[at];
        let kinds = [(1, it.known), (2, it.sound), (3, it.phone)];
        let kinds = kinds.into_iter().filter(|(_, is)| *is);
        kinds.map(|(kind, _)| KindId(kind)).collect()
    }

    fn row_of(&self, at: usize) -> Row {
        let it = &self.things[at];
        let folded = |text: &str| frame::text::folded_letters(text);
        let kinds = self.kinds(at);
        let kinds_said = kinds.iter().map(|kind| SHOWN[kind.0 as usize]);
        let words = kinds_said.chain([KINDS[it.kind as usize].1, self.word(at)]);
        let words = words.map(|word| self.words.say(word)).collect::<Vec<_>>();
        let words = words.join(" ");
        Row {
            id: RowId(at as u32),
            name: folded(&it.name),
            text: folded(&it.name),
            words: words.split(' ').map(folded).collect(),
            kinds,
            quiet: false,
            helper: false,
            allowed: (self.show_shut_out || !it.shut_out)
                && (self.show_before || !it.before || it.known),
            leads_to: Some(if self.many { SEVERAL } else { MAIN }),
            enter: None,
            heading: u32::from(!it.known),
            place: 0,
            hidden: false,
        }
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows: Vec<_> = self.live().map(|at| self.row_of(at)).collect();
        rows.sort_by_key(|row| row.heading);
        rows
    }

    fn see(&mut self, state: StateId) -> View {
        let why = self.why_not(state);
        let settings = state == PREFS;
        let bare = why.is_some() || (settings && self.why_not(self.home()).is_some());
        // Without the radio there is nothing to search, in the settings neither.
        let shut = self.why_not(self.home()).filter(|_| self.off || self.down);
        let shut = shut.map(|why| self.words.why(why));
        let mut view = View {
            shape: if state == SHEET {
                Shape::Wide
            } else {
                Shape::Open
            },
            has_page: state != SHEET,
            search: (state != SHEET).then(|| SearchBox {
                asleep: shut.is_some(),
                why: shut,
                text: if state == NOTHING {
                    letters(&self.words.say("anvil"))
                } else {
                    Vec::new()
                },
            }),
            rows: if bare || state == SHEET {
                Vec::new()
            } else {
                self.rows()
            },
            selected: Some(RowId(self.here as u32)),
            no_selection: bare || state == SHEET,
            fields: Vec::new(),
            commands: Vec::new(),
            tabs: Vec::new(),
            open_tab: None,
            question: None,
            countdown: None,
            bar: self.bar(state),
            context: (state == SEVERAL).then_some(0),
            homes: self.homes(),
            start_on: (state == EDITING && !self.begun).then_some(NAME),
        };
        if state == SHEET {
            return view;
        }
        view.commands = self.top();
        if settings {
            self.settings(&mut view);
            return view;
        }
        let why = why.map(|why| self.words.why(why));
        let picking = self
            .many
            .then(|| self.words.why(because!("Pick one thing for this")));
        for (id, name) in [(HOME, "Thing"), (SET, "Its settings"), (INFO, "About it")] {
            let why = why.or(picking.filter(|_| id != HOME));
            view.tabs
                .push(tab(&mut self.words, id, Chord::None, name, why));
        }
        view.open_tab = why.is_none().then_some(HOME);
        if let Some(why) = why {
            self.stopped(state, why, &mut view);
        } else if self.many {
            self.several(&mut view);
        } else {
            self.page(state, &mut view);
        }
        self.ask(state, &mut view);
        view
    }

    fn homes(&self) -> Homes {
        Homes {
            after_settings: Some(self.home()),
            after_nothing: Some(if self.many { SEVERAL } else { MAIN }),
        }
    }

    fn bar(&mut self, state: StateId) -> Bar {
        let from = if state == PREFS { self.home() } else { state };
        let w = &mut self.words;
        let live = self.things.iter().filter(|it| !it.gone).count();
        let (says, tone) = match from {
            OFF => (w.label("The radio is off"), Tone::Plain),
            DOWN => (w.label("The radio stopped at 10:20"), Tone::Err),
            LOADING => (w.label("Looking around"), Tone::Busy),
            REFRESHING => (w.label("Looking around for more"), Tone::Busy),
            EMPTY => (w.label("Nothing is here yet"), Tone::Plain),
            SHEET => (
                w.label("Left: what is. Right: what Enter does."),
                Tone::Plain,
            ),
            STALE => (w.label("Nobody has looked since 10:20"), Tone::Warn),
            COUNTDOWN => {
                let before = w.say(MANNERS[self.trial.0 as usize].0);
                let says = w.fill("Goes back to {} in {} s", &[&before, "{left}"]);
                (w.keep(says), Tone::Warn)
            }
            NOTHING => {
                let says = match self.hidden() {
                    Some((count, by)) => {
                        let count = count.to_string();
                        self.words.fill("{} found, hidden by {}", &[&count, &by])
                    }
                    None => self
                        .words
                        .fill("None of these {} is it", &[&live.to_string()]),
                };
                (self.words.keep(says), Tone::Plain)
            }
            _ if state == PREFS => {
                let says = w.sentence("{} things", &[&live.to_string()]);
                (says, Tone::Plain)
            }
            _ if self.many => {
                let picks = self.picks.len().to_string();
                let says = w.sentence("{} of {} picked", &[&picks, &live.to_string()]);
                (says, Tone::Plain)
            }
            _ => (self.rest, Tone::Plain),
        };
        let asleep = match from {
            OFF | DOWN | LOADING => self.why_not(from),
            COUNTDOWN => Some(because!("Answer the question first")),
            _ => None,
        };
        let goto = match from {
            EMPTY | NOTHING => LOADING,
            _ => REFRESHING,
        };
        Bar {
            says,
            at_rest: true,
            tone,
            holds: matches!(from, OFF | DOWN),
            runs: false,
            told: false,
            look: Look {
                asleep: asleep.is_some(),
                why: asleep.map(|why| self.words.why(why)),
                goto: Some(Goto::State(goto)),
            },
            own_keys: false,
        }
    }

    /// The line over the list.
    fn top(&mut self) -> Vec<Command> {
        let w = &mut self.words;
        let name = if self.off {
            "Turn the radio on"
        } else {
            "Turn the radio off"
        };
        let to = if self.off { MAIN } else { OFF };
        let down = self
            .down
            .then(|| w.why(because!("The radio service has stopped")));
        vec![
            command(w, LOOK, Chord::F(5), Place::Top, "Look around").role(Role::Look),
            command(w, POWER, alt('w'), Place::Top, name)
                .to(Goto::State(to))
                .asleep(down),
            command(
                w,
                GEAR,
                Chord::AltEnter,
                Place::Top,
                "Settings of the radio",
            )
            .role(Role::Settings),
        ]
    }

    /// What Enter does with a thing: the sign, the word, and why it cannot.
    fn enter(&self, at: usize) -> (Sign, &'static str, Option<Reason>) {
        let it = &self.things[at];
        let (sign, word) = match (it.known, it.joined) {
            (false, _) => (Sign::Plus, "Meet"),
            (true, true) => (Sign::Btoff, "Leave"),
            (true, false) => (Sign::Bt, "Join"),
        };
        let why = if let Some(joins) = it.turning {
            let because = match joins {
                true => because!("Joining {}"),
                false => because!("Leaving {}"),
            };
            Some(self.words.because(because, [&it.name]))
        } else if it.shut_out {
            Some(self.words.because(because!("Let {} in first"), [&it.name]))
        } else {
            None
        };
        (sign, word, why)
    }

    /// The page of a thing.
    fn page(&mut self, state: StateId, view: &mut View) {
        let it = self.it().clone();
        let at = Place::Page;
        let (_, word, why) = self.enter(self.here);
        let w = &mut self.words;
        let name = format!("{} {}", w.say(word), it.name);
        let mut join = named(JOIN, alt('c'), at, w.keep(name)).main();
        let why = why.map(|why| w.keep_reason(why));
        join = join.asleep(why);
        if !it.known && why.is_none() {
            join = join.to(Goto::State(FORM));
        }
        let of = |w: &mut Words, sentence: &str| w.sentence(sentence, &[&it.name]);
        let no_sound = (!it.sound).then(|| w.why_of(because!("{} makes no sound"), [&it.name]));
        let no_mic = (!it.mic).then(|| w.why_of(because!("{} cannot hear"), [&it.name]));
        let stranger = (!it.known).then(|| w.why_of(because!("{} is no friend yet"), [&it.name]));
        let block = if it.shut_out {
            "Let {} in"
        } else {
            "Shut {} out"
        };
        let sound = named(SOUND, alt('o'), at, of(w, "Play through {}"))
            .holds(of(w, "Play elsewhere than {}"), w.label("Plays elsewhere"))
            .done(of(w, "Plays through {}"))
            .asleep(no_sound);
        let mic = named(MIC, alt('i'), at, of(w, "Listen with {}"))
            .holds(of(w, "Stop listening with {}"), w.label("Listens no more"))
            .done(of(w, "Listens with {}"))
            .asleep(no_mic);
        view.commands.extend([
            join,
            sound,
            mic,
            named(BLOCK, alt('b'), at, of(w, block)),
            named(FORGET, alt('d'), at, of(w, "Drop {}"))
                .to(Goto::State(CONFIRM))
                .asleep(stranger),
            command(w, PICK, alt('x'), at, "Pick more than one").to(Goto::State(SEVERAL)),
        ]);
        let copy = |w: &mut Words, id, key, tab, name: &str| {
            command(w, id, alt(key), Place::Tab(tab), name).role(Role::Copy)
        };
        view.commands.extend([
            copy(w, COPY, 'y', HOME, "Copy the number"),
            copy(w, COPY_INFO, 'y', INFO, "Copy the number"),
            copy(w, COPY_MODEL, 'm', INFO, "Copy the maker's code"),
            command(w, REVEAL, alt('v'), Place::Tab(SET), "Show the word").role(Role::Reveal(PASS)),
        ]);
        for (at, thing) in self.things.iter().enumerate() {
            if thing.gone || thing.news == 0 || !thing.known {
                continue;
            }
            let place = Place::Row(RowId(at as u32));
            let files = w.sentence("Open its {} files", &[&thing.news.to_string()]);
            let opens = w.label("The folder is open");
            view.commands.extend([
                named(FILES, alt('e'), place, files).done(opens),
                command(w, MARK, alt('n'), place, "I have seen them"),
            ]);
        }
        view.fields = self.fields(state);
        view.fields.extend(self.more_fields());
    }

    fn manner(&mut self, id: FieldId, zone: Zone, chosen: u32) -> Field {
        let w = &mut self.words;
        let names = MANNERS.map(|(name, _)| name);
        let control = pick(w, &names, chosen, Layout::Line);
        field(w, id, "Manner", zone, control)
    }

    /// The fields of the first tab.
    fn fields(&mut self, state: StateId) -> Vec<Field> {
        let zone = Zone::Tab(HOME);
        let it = self.it().clone();
        let editing = state == EDITING;
        let mut manner = self.manner(MANNER, zone, it.manner).help(
            &mut self.words,
            "Voices adds the microphone and thins the rest",
        );
        if self.failed == Some(self.here) {
            manner.failed = Some(Failed {
                says: None,
                wanted: Some(Value::Pick(Some(OptionId(2)))),
                theirs: None,
            });
        }
        let w = &mut self.words;
        let absent = editing.then(|| w.why_of(because!("{} is not joined"), [&it.name]));
        let kinds = KINDS.map(|(_, name)| name);
        let kind = pick(w, &kinds, if editing { 2 } else { it.kind }, Layout::Line);
        let mut kind = field(w, KIND, "Sort", zone, kind).help(w, "The picture it has here");
        kind.saving = editing;
        let level = slider(w.number("loudness", 55), 0, 100, 5);
        let name = if editing {
            w.say("Moss by the window")
        } else {
            it.name
        };
        let minutes = if editing { 400 } else { 15 };
        vec![
            field(w, TRUST, "Welcome", zone, switch(true)).help(w, "It may join without asking"),
            field(w, FIRST, "First choice", zone, switch(false))
                .help(w, "Sound goes there once it joins")
                .off(absent),
            manner,
            field(w, LEVEL, "Loudness", zone, level)
                .unit(w, "%")
                .help(w, "It sounds while you move it"),
            kind,
            field(w, SLEEPS, "Sleeps in", zone, number(minutes, 0, 120, 5))
                .unit(w, " min")
                .help(w, "It leaves after so much silence")
                .rule(w, "Sleeps in takes 0 to 120 minutes"),
            field(w, NAME, "Its name", zone, text(&name, false)).help(w, "All lists show it"),
        ]
    }

    /// The fields of the second tab.
    fn more_fields(&mut self) -> Vec<Field> {
        let zone = Zone::Tab(SET);
        let w = &mut self.words;
        let at = (w.number("charge from", 70), w.number("charge to", 85));
        let charge = pair(at, (40, 100), 5, &[(0, 0), (50, 20), (100, 100)]);
        let at = (w.number("quiet from", 21), w.number("quiet to", 31));
        let quiet = pair(at, (18, 34), 4, &[(18, 0), (24, 55), (34, 100)]);
        let parts = [192, 0, 2, 7, 24];
        let names = ["part 1", "part 2", "part 3", "part 4", "part 5"];
        let parts = std::array::from_fn(|at| Some(w.number(names[at], parts[at]) as u32));
        let address = kit_core::core::field::Control::Address {
            parts,
            held: 0,
            moved_on: false,
        };
        let codecs = pick(w, &CODECS, 2, Layout::Grid(4));
        let tones = pick(w, &TONES, 3, Layout::Reel);
        let mut hours = field(w, QUIET, "Hush", zone, quiet).help(w, "No chime in these hours");
        hours.wording.format = CLOCK;
        let pass = w.say("winter-ladder-19");
        let mut pass = field(w, PASS, "Word", zone, text(&pass, false))
            .help(w, "Asked of others who want to join");
        pass.secret = true;
        let note = w.say("The left one hums a little.\nBought in spring");
        vec![
            field(w, CHARGE, "Fill", zone, charge)
                .unit(w, "%")
                .help(w, "Begins at the lower mark and ends at the upper"),
            hours,
            field(w, ADDRESS, "Its net", zone, address)
                .help(w, "The blue bits are the net. They can be dragged")
                .rule(w, "Every part takes 0 to 255, the last one 0 to 32"),
            pass,
            field(w, NOTE, "Remarks", zone, text(&note, true))
                .help(w, "Shift Enter begins a new line"),
            field(w, CODEC, "Packing", zone, codecs).help(w, "How the sound is packed"),
            field(w, TONE, "Colour", zone, tones).help(w, "How the thing itself sounds"),
        ]
    }

    /// The page of several things.
    fn several(&mut self, view: &mut View) {
        if self.picks.is_empty() {
            self.picks.push(self.here);
        }
        let picked: Vec<_> = self
            .picks
            .iter()
            .map(|at| self.things[*at].clone())
            .collect();
        let count = picked.len();
        let known = picked.iter().filter(|it| it.known).count();
        let ready: Vec<_> = picked
            .iter()
            .filter(|it| it.known && !it.shut_out)
            .collect();
        let to_join = ready.iter().filter(|it| !it.joined).count();
        let all_out = picked.iter().all(|it| it.shut_out);
        let silent = !picked.iter().any(|it| it.sound);
        let here = self.things[self.here].name.clone();
        let is_picked = self.picks.contains(&self.here);
        let w = &mut self.words;
        let why = ready
            .is_empty()
            .then(|| w.why(because!("None of them can be joined")));
        let one = w.why(because!("Pick one thing for this"));
        let (word, n) = if to_join > 0 || ready.is_empty() {
            ("Join {}", to_join)
        } else {
            ("Leave {}", ready.len())
        };
        let shown = |n: usize| n.to_string();
        let at = Place::Page;
        let stranger = (known == 0).then(|| w.why(because!("None of them is known")));
        let block = if all_out { "Let {} in" } else { "Shut {} out" };
        let things = w.fill("{} things", &[&shown(count)]);
        let pick = if is_picked { "Put {} back" } else { "Pick {}" };
        let mut commands = vec![
            named(JOIN, alt('c'), at, w.sentence(word, &[&shown(n)]))
                .main()
                .asleep(why),
            command(w, SOUND, alt('o'), at, "Play through it").asleep(Some(one)),
            command(w, MIC, alt('i'), at, "Listen with it").asleep(Some(one)),
            named(BLOCK, alt('b'), at, w.sentence(block, &[&things])),
            named(
                FORGET,
                alt('d'),
                at,
                w.sentence("Drop {}", &[&shown(known)]),
            )
            .to(Goto::State(CONFIRM))
            .asleep(stranger),
            named(PICK, alt('x'), at, w.sentence(pick, &[&here])).on_space(),
            command(
                w,
                ALL,
                Chord::Ctrl('a' as u32),
                at,
                "Pick all that is shown",
            ),
            command(w, NONE, alt('k'), at, "Pick nothing")
                .to(Goto::State(MAIN))
                .on_esc(),
        ];
        for (id, key, name, done, why) in [
            (AGAIN, 'g', "Join again", "{} join again", why),
            (
                USUAL,
                't',
                "Usual settings",
                "Usual settings for {}",
                stranger,
            ),
            (COPY_ALL, 'y', "Copy the numbers", "{} copied", None),
            (HUSH, 'u', "Hush them", "{} are hushed", stranger),
        ] {
            let done = w.sentence(done, &[&shown(count)]);
            commands.push(command(w, id, alt(key), at, name).done(done).asleep(why));
        }
        view.commands.extend(commands);
        let zone = Zone::Tab(HOME);
        let silent = silent.then(|| w.why(because!("None of them makes a sound")));
        let mixed = count > 1;
        let mut trust = field(w, ALL_TRUST, "Welcome", zone, switch(true)).help(
            w,
            if mixed {
                "On for some"
            } else {
                "It may join without asking"
            },
        );
        trust.mixed = mixed;
        let level = slider(w.number("loudness", 55), 0, 100, 5);
        let mut level = field(w, ALL_LEVEL, "Loudness", zone, level)
            .unit(w, "%")
            .help(w, "Moving it sets all of them")
            .off(silent);
        level.mixed = mixed && silent.is_none();
        let sleeps = field(w, ALL_SLEEP, "Sleeps in", zone, number(15, 0, 120, 5))
            .unit(w, " min")
            .help(w, "The same for all of them")
            .rule(w, "Sleeps in takes 0 to 120 minutes");
        let manner = self.manner(ALL_MANNER, zone, 0).off(silent);
        let manner = manner.help(&mut self.words, "The same for all of them");
        view.fields = vec![trust, manner, level, sleeps];
    }

    /// The page while there is nothing to be about.
    fn stopped(&mut self, state: StateId, why: Label, view: &mut View) {
        let hidden = self.hidden().is_some();
        let w = &mut self.words;
        let at = Place::Page;
        let main = match state {
            OFF => Some(
                command(w, TURN_ON, Chord::None, at, "Turn the radio on").to(Goto::State(MAIN)),
            ),
            DOWN => Some(
                command(w, START, alt('r'), at, "Start the service again").to(Goto::State(LOADING)),
            ),
            EMPTY => Some(
                command(w, SCAN, Chord::None, at, "Look for new things").to(Goto::State(LOADING)),
            ),
            NOTHING if hidden => {
                Some(command(w, OPTIONS, Chord::None, at, "Open the settings").role(Role::Settings))
            }
            NOTHING => {
                Some(command(w, SCAN, Chord::None, at, "Look for it").to(Goto::State(LOADING)))
            }
            _ => None,
        };
        view.commands.extend(main.map(Does::main));
        for (id, key, name) in [
            (SOUND, 'o', "Play through it"),
            (MIC, 'i', "Listen with it"),
            (BLOCK, 'b', "Shut it out"),
            (FORGET, 'd', "Drop it"),
            (PICK, 'x', "Pick more than one"),
        ] {
            view.commands
                .push(command(w, id, alt(key), at, name).asleep(Some(why)));
        }
        if state == NOTHING {
            view.commands.push(
                command(w, CLEAR, Chord::Esc, Place::Top, "Empty the search")
                    .role(Role::ClearSearch)
                    .on_esc(),
            );
        }
    }

    fn settings(&mut self, view: &mut View) {
        let home = self.home();
        let stopped = matches!(home, OFF | DOWN);
        let why = self.why_not(home).filter(|_| stopped);
        let why = why.map(|why| self.words.why(why));
        let down = why.filter(|_| home == DOWN);
        let (shut_out, before) = (self.show_shut_out, self.show_before);
        let w = &mut self.words;
        for (id, key, name) in [
            (GENERAL, Chord::None, "In general"),
            (MEETING, Chord::None, "Meeting others"),
            (MESSAGES, Chord::F(1), "What was said"),
        ] {
            view.tabs.push(tab(w, id, key, name, None));
        }
        view.open_tab = Some(GENERAL);
        let (one, two) = (Zone::Tab(GENERAL), Zone::Tab(MEETING));
        let mut only = pick(w, &SHOWN, 0, Layout::Line);
        if let kit_core::core::field::Control::Pick { chosen, .. } = &mut only {
            *chosen = Some(OptionId(self.only));
        }
        let login = pick(w, &["As before", "Yes", "No"], 0, Layout::Line);
        let own_name = w.say("workbench");
        let mut asking_for = field(w, ASKING_FOR, "So long", two, slider(0, 0, 60, 1))
            .unit(w, " min")
            .help(w, "All the way left it never ends");
        asking_for.wording.zero = Some(w.label("For ever"));
        view.fields = vec![
            field(w, ONLY, "The list has", one, only).help(w, "Other things are left out"),
            field(w, SHUT_OUT, "Shut out ones", one, switch(shut_out))
                .help(w, "Shown, so that they can be let in"),
            field(w, BEFORE, "Seen before", one, switch(before)).help(w, "Not near by now"),
            field(w, LOGIN, "At the start", one, login)
                .help(w, "The radio after a login")
                .off(down),
            field(w, POWER_UP, "Wake to join", one, switch(true))
                .help(w, "Joining turns the radio on")
                .off(down),
            field(w, REJOIN, "Join after sleep", one, switch(true)).help(w, "Things may differ"),
            field(w, WAIT, "Wait for all parts", one, switch(true))
                .help(w, "Joined once every part answers"),
            field(w, OWN_NAME, "Its name", two, text(&own_name, false))
                .help(w, "What others see")
                .off(why),
            field(w, SEEN, "Can be found", two, switch(false))
                .help(w, "Others near by see this computer")
                .off(why),
            field(w, SEEN_FOR, "So long", two, slider(3, 1, 60, 1))
                .unit(w, " min")
                .help(w, "Then it hides again")
                .off(why),
            field(w, ASKING, "Others may ask", two, switch(true))
                .help(w, "New things may ask to join")
                .off(why),
            asking_for.off(why),
            field(w, TRUST_NEW, "Welcome new ones", two, switch(true))
                .help(w, "Set once they are known"),
        ];
        view.commands.push(
            command(
                w,
                LOG_ALL,
                alt('l'),
                Place::Tab(MESSAGES),
                "What all panels said",
            )
            .done(w.label("What all panels said is open")),
        );
    }

    /// The names of what a question would drop.
    fn dropped(&self) -> Vec<usize> {
        if self.many {
            let known = |at: &&usize| self.things[**at].known;
            self.picks.iter().filter(known).copied().collect()
        } else {
            vec![self.here]
        }
    }

    /// Those names, or how many there are.
    fn dropped_name(&self) -> String {
        let of = self.dropped();
        let names: Vec<_> = of.iter().map(|at| self.things[*at].name.as_str()).collect();
        match &names[..] {
            [one] => (*one).into(),
            [some @ .., last] if some.len() < 3 => {
                self.words.fill("{} and {}", &[&some.join(", "), last])
            }
            _ => self.words.fill("{} things", &[&names.len().to_string()]),
        }
    }

    fn ask(&mut self, state: StateId, view: &mut View) {
        let at = Place::Question;
        let (says, act, back) = match state {
            CONFIRM => {
                let name = self.dropped_name();
                let w = &mut self.words;
                let says = w.sentence("{} must be met again before it can join", &[&name]);
                let act = named(YES, Chord::Enter, at, w.sentence("Drop {}", &[&name]));
                let act = act
                    .done(w.sentence("{} is dropped", &[&name]))
                    .to(Goto::State(MAIN));
                (says, act, Goto::Back)
            }
            FORM => {
                let name = self.it().name.clone();
                let w = &mut self.words;
                let says = w.sentence("Type the figures that {} shows", &[&name]);
                let act = named(YES, Chord::Enter, at, w.sentence("Meet {}", &[&name]));
                let act = act
                    .done(w.sentence("{} is known now", &[&name]))
                    .to(Goto::State(MAIN));
                let act = act.asleep(Some(w.why(because!("Type all six figures first"))));
                let zone = Zone::Question;
                let mut code = field(w, CODE, "Figures", zone, text("", false))
                    .help(w, "Six of them, on the thing itself")
                    .rule(w, "There are six figures");
                code.first = true;
                view.fields.extend([
                    code,
                    field(w, NEW_NAME, "Its name", zone, text(&name, false))
                        .help(w, "All lists show it"),
                    field(w, NEW_TRUST, "Welcome", zone, switch(true))
                        .help(w, "It may join without asking"),
                ]);
                (says, act, Goto::Back)
            }
            COUNTDOWN => {
                let (before, now) = self.trial;
                let w = &mut self.words;
                let [before, now] = [before, now].map(|at| w.say(MANNERS[at as usize].0));
                let act = named(YES, Chord::Enter, at, w.sentence("Stay with {}", &[&now]));
                let act = act
                    .done(w.sentence("Manner {}", &[&now]))
                    .to(Goto::State(MAIN));
                view.countdown = Some(Countdown {
                    seconds: self.left.take().unwrap_or(TRIAL),
                    in_bar: true,
                });
                (w.sentence("Back to {}", &[&before]), act, Goto::State(MAIN))
            }
            _ => return,
        };
        let w = &mut self.words;
        let no = if state == COUNTDOWN {
            named(NO, Chord::Esc, at, says)
        } else {
            command(w, NO, Chord::Esc, at, "Leave it")
        };
        view.commands.extend([no.to(back), act.main()]);
        view.question = Some(Question {
            says,
            esc: back,
            firm: None,
        });
    }

    // ---- What happens ----

    /// The state as it would be drawn now, laid over what is open.
    fn follow(&mut self) -> Act {
        let state = self.state;
        Act::Follow(Box::new(self.see(state)), true)
    }

    fn says(&mut self, sentence: &str, part: &str, tone: Tone) -> Act {
        let label = self.words.sentence(sentence, &[part]);
        Act::Say(Say::Own(label), tone, None)
    }

    fn start(&mut self, work: Work, takes: u64) {
        self.works.retain(|(_, other)| *other != work);
        self.works.push((self.now + takes, work));
    }

    /// The panel's part of a command.
    fn run(
        &mut self,
        id: kit_core::core::ids::CommandId,
        state: StateId,
        engine: &Engine,
    ) -> Vec<Act> {
        let here = self.here;
        let name = self.it().name.clone();
        match id {
            POWER | TURN_ON => {
                self.off = !self.off;
                (self.many, self.picks) = (false, Vec::new());
                self.works.clear();
            }
            START => (self.down, self.loading) = (false, true),
            SCAN => self.loading = true,
            YES if state == CONFIRM => {
                for at in self.dropped() {
                    self.things[at].gone = true;
                    self.picks.retain(|it| *it != at);
                }
                self.many = false;
                let first = self.live().next();
                self.here = first.unwrap_or(0);
            }
            YES if state == FORM => {
                let new = engine
                    .view()
                    .any_field(NEW_NAME)
                    .and_then(|at| engine.value_at(at));
                let trust = engine
                    .view()
                    .any_field(NEW_TRUST)
                    .and_then(|at| engine.value_at(at));
                let thing = &mut self.things[here];
                (thing.known, thing.joined) = (true, true);
                if let Some(Value::Words(new)) = new {
                    let new = string(&new);
                    if !new.trim().is_empty() {
                        thing.name = new.trim().to_owned();
                    }
                }
                let row = RowId(here as u32);
                return trust
                    .map(|it| Act::Remember(row, TRUST, it))
                    .into_iter()
                    .collect();
            }
            _ if state == CONFIRM || state == FORM || state == COUNTDOWN => {}
            PICK if state == SEVERAL => return self.flip(here),
            PICK => (self.many, self.picks) = (true, vec![here]),
            NONE => (self.many, self.picks) = (false, Vec::new()),
            ALL => {
                let shown = engine.view().rows.iter().filter(|row| !row.hidden);
                let shown: Vec<_> = shown.map(|row| row.id.0 as usize).collect();
                let picks = std::mem::take(&mut self.picks);
                let all = self
                    .live()
                    .filter(|at| picks.contains(at) || shown.contains(at));
                self.picks = all.collect();
                return vec![Act::Go(Goto::State(SEVERAL))];
            }
            BLOCK if self.many => {
                let out = self.picks.iter().all(|at| self.things[*at].shut_out);
                for at in &self.picks {
                    let it = &mut self.things[*at];
                    it.shut_out = !out;
                    it.joined &= out;
                    it.turning = None;
                }
                let says = if out { "{} let in" } else { "{} shut out" };
                let count = self.picks.len().to_string();
                return vec![
                    Act::Go(Goto::State(SEVERAL)),
                    self.says(says, &count, Tone::Ok),
                ];
            }
            BLOCK => {
                let it = &mut self.things[here];
                it.shut_out = !it.shut_out;
                it.joined &= !it.shut_out;
                it.turning = None;
                let says = if it.shut_out {
                    "{} is shut out"
                } else {
                    "{} is let in"
                };
                return vec![self.follow(), self.says(says, &name, Tone::Ok)];
            }
            MARK => {
                self.things[here].news = 0;
                return vec![Act::Go(Goto::State(MAIN)), self.says("Seen", "", Tone::Ok)];
            }
            JOIN if self.many => {
                let ready = |it: &&usize| {
                    let it = &self.things[**it];
                    it.known && !it.shut_out
                };
                let ready: Vec<_> = self.picks.iter().filter(ready).copied().collect();
                let join = ready.iter().any(|at| !self.things[*at].joined);
                let turned = ready.iter().filter(|at| self.things[**at].joined != join);
                let turned = turned.count().to_string();
                for at in ready {
                    self.things[at].joined = join;
                }
                let says = if join { "{} joined" } else { "{} left" };
                return vec![
                    Act::Go(Goto::State(SEVERAL)),
                    self.says(says, &turned, Tone::Ok),
                ];
            }
            JOIN if self.it().known => {
                let join = !self.it().joined;
                self.things[here].turning = Some(join);
                self.start(Work::Turn(here), JOINS);
                let says = if join { "Joining {}" } else { "Leaving {}" };
                let says = self.words.sentence(says, &[&name]);
                return vec![
                    self.follow(),
                    Act::Say(Say::Own(says), Tone::Busy, Some(JOINS + 200)),
                ];
            }
            _ => {}
        }
        Vec::new()
    }

    /// Picks a thing, or puts it back.
    fn flip(&mut self, at: usize) -> Vec<Act> {
        match self.picks.iter().position(|it| *it == at) {
            Some(place) => drop(self.picks.remove(place)),
            None => {
                self.picks.push(at);
                self.picks.sort_unstable();
            }
        }
        self.many = !self.picks.is_empty();
        vec![Act::Go(Goto::State(self.home()))]
    }

    fn saved(&mut self, id: FieldId, value: &Value, state: StateId) -> Vec<Act> {
        match (id, value) {
            (MANNER, Value::Pick(Some(OptionId(new)))) => {
                self.failed = self.failed.filter(|at| *at != self.here);
                let before = std::mem::replace(&mut self.things[self.here].manner, *new);
                if before != *new && matches!(state, MAIN | REFRESHING | STALE) {
                    self.trial = (before, *new);
                    return vec![Act::Go(Goto::State(COUNTDOWN))];
                }
            }
            (NAME, Value::Words(new)) => {
                let new = string(new);
                if !new.trim().is_empty() {
                    self.things[self.here].name = new.trim().to_owned();
                    return vec![self.follow()];
                }
            }
            (KIND, Value::Pick(Some(OptionId(new)))) => {
                self.things[self.here].kind = *new;
                return vec![self.follow()];
            }
            (ONLY, Value::Pick(Some(OptionId(new)))) => self.only = *new,
            (SHUT_OUT, Value::Switch(on)) => {
                self.show_shut_out = *on;
                return vec![Act::Rows(self.rows())];
            }
            (BEFORE, Value::Switch(on)) => {
                self.show_before = *on;
                return vec![Act::Rows(self.rows())];
            }
            _ => {}
        }
        Vec::new()
    }

    /// The manner that was tried goes.
    fn go_back(&mut self) -> Vec<Act> {
        let (before, _) = self.trial;
        self.things[self.here].manner = before;
        let name = self.words.say(MANNERS[before as usize].0);
        vec![
            Act::Remember(
                RowId(self.here as u32),
                MANNER,
                Value::Pick(Some(OptionId(before))),
            ),
            self.says("Back to {}", &name, Tone::Ok),
        ]
    }

    /// The service has done something.
    fn finish(&mut self, work: Work) -> Vec<Act> {
        match work {
            Work::Turn(at) => {
                let Some(join) = self.things[at].turning.take() else {
                    return Vec::new();
                };
                self.things[at].joined = join;
                let name = self.things[at].name.clone();
                let says = if join { "{} has joined" } else { "{} has left" };
                vec![self.follow(), self.says(says, &name, Tone::Ok)]
            }
            Work::Look => {
                let done = self.words.label("The list is up to date");
                vec![Act::Settle(Some(Say::Own(done)), Some(self.rest))]
            }
            Work::Load => {
                (self.loading, self.empty) = (false, false);
                let homes = Act::Homes(self.homes());
                if self.state == LOADING {
                    vec![homes, Act::Go(Goto::State(MAIN))]
                } else {
                    vec![homes]
                }
            }
        }
    }
}

impl Host for Gear {
    fn draw(&mut self, state: StateId) -> View {
        self.state = state;
        if state == SEVERAL {
            self.many = true;
        } else if matches!(state, MAIN | EDITING) {
            self.many = false;
        }
        if state == LOADING {
            self.loading = true;
            self.start(Work::Load, LOOKS);
        }
        if state == REFRESHING {
            self.start(Work::Look, LOOKS);
        }
        let view = self.see(state);
        self.begun |= state == EDITING;
        view
    }

    fn hear(&mut self, engine: &Engine, effect: &Effect) -> Vec<Act> {
        let state = engine.state();
        match effect {
            Effect::Row(id) => self.here = id.0 as usize,
            Effect::Tick(id) => {
                self.here = id.0 as usize;
                return self.flip(self.here);
            }
            Effect::Command { id, .. } => return self.run(*id, state, engine),
            Effect::Save(id, value) => return self.saved(*id, value, state),
            Effect::Dropped(MANNER) => self.failed = None,
            Effect::Cancelled | Effect::TimeUp if state == COUNTDOWN => return self.go_back(),
            Effect::LaidOver(_) => self.start(Work::Look, LOOKS),
            Effect::Sifted(_) => {
                let words = string(engine.search().0);
                let words = words.split_whitespace();
                self.asked = words.map(frame::text::folded_letters).collect();
            }
            Effect::Changed(CODE, Value::Words(code)) => {
                let code = string(code);
                let figures = code.chars().all(|it| it.is_ascii_digit());
                return vec![
                    Act::Wrong(CODE, !figures || code.len() > 6),
                    Act::Sleep(YES, !figures || code.len() != 6),
                ];
            }
            _ => {}
        }
        Vec::new()
    }
}
