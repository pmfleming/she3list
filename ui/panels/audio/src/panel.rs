//! The panel's part of the engine: what it hands over to be shown, and what it does
//! with what the engine tells. Everything it knows is in [`Model`]; how it looks is in
//! [`crate::face`].
//!
//! There is one way from a change to the screen. Whatever happens, by a key or by the
//! daemon, goes to the model, which gives back a [`Turn`]. [`Audio::after`] sends what is
//! asked, and answers the engine with the acts that bring its drawing up to date.

use std::cell::Cell;

use audio_core::hand::{LevelKey, Touch};
use audio_core::model::{Doing, Goes, Model, Thing, Went};
use audio_core::news::Turn;
use audio_core::seam::{Kind, News, Now, Setting, ThingId};
use audio_core::seats::{SEATS, Window, window};
use audio_core::show::{Bottom, Colour, Pin, Stage, Why, Word};
use audio_core::wish::{Walk, Wish};
use frame::parts::*;
use frame::text::folded_letters;
use frame::words::{Instead, Words};
use frame::{Looks, Meant};
use kit::because;
use kit::chart::Spot;
use kit::flow;
use kit::seam::Grip as Over;
use kit_core::core::engine::{Engine, Focus};
use kit_core::core::field::{Control, Field, Value, Zone};
use kit_core::core::find::Row;
use kit_core::core::ids::{CommandId, FieldId, Label, RowId, StateId, TabId};
use kit_core::core::input::{Act, Effect, Grip, Key};
use kit_core::core::say::{Say as Said, Tone};
use kit_core::core::view::{
    Bar, Chord, Goto, Homes, Look, Panel, Place, Role, SearchBox, Shape, StateFacts, View,
};
use kit_core::desk::Host;
use kit_core::desk::words::{Texts, letters, string};

use crate::ids::*;
use crate::picture::{About, MIDDLE, TOP, end_of, is_on_tile};
use crate::said::{Voice, link};
use crate::source::Source;

/// So many messages are kept.
const KEPT: usize = 100;
/// The hand pulls a program when it is this far from where it took hold.
const MOVED: f32 = 6.;

/// Something the panel has said.
pub struct Note {
    /// The minute of the day where the owner is.
    pub minute: u32,
    pub tone: Tone,
    pub text: String,
}

/// What a field is called, its help, and why it sleeps.
type Called = (Label, Option<Label>, Option<Label>);

pub(crate) fn called(field: &Field) -> Called {
    (field.name, field.help, field.why)
}

/// What is seen of the panel, as far as its sentences depend on it.
#[derive(Clone, Copy, PartialEq, Default)]
pub struct Seen {
    /// Only the list.
    pub narrow: bool,
    /// What has the marker.
    pub focus: Option<Focus>,
    /// The field that has it.
    pub field: Option<FieldId>,
    /// What that field is called and how it is explained.
    pub called: Option<Called>,
    /// A field is open.
    pub editing: bool,
}

/// Something on a seat of the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Program(ThingId),
    Goal(Goes),
}

/// A program that the hand pulls to the output.
#[derive(Clone, Copy)]
pub struct Pull {
    pub program: ThingId,
    /// Where its line begins.
    pub from: Spot,
    /// Where the hand took hold,
    begun: Spot,
    /// and where it is.
    pub at: Spot,
    pub moved: bool,
}

impl Pull {
    /// Is it over the output?
    pub fn is_over(&self) -> bool {
        self.moved && is_on_tile(About::Output, self.at)
    }
}

/// A hand on a picture. The engine finds the field of a gesture by its place on the page
/// and does not know when that has become another one, so it is noted here where the hand
/// began.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Press {
    field: FieldId,
    /// The thing of the page.
    thing: Option<ThingId>,
    /// There was something to hold.
    holds: bool,
}

/// What is under the hand on a column.
enum Under {
    Seat(usize),
    /// The count of those that are not seen, after the seats or before them.
    Count(bool),
    Nothing,
}

/// The rows as the engine has them: who, and under what heading.
type Shown = Vec<(u32, u32)>;

/// The Audio panel.
pub struct Audio {
    pub(crate) model: Model,
    pub(crate) words: Words,
    pub(crate) notes: Vec<Note>,
    pub(crate) seen: Cell<Seen>,
    /// The state that was drawn last.
    pub(crate) state: StateId,
    /// What is looked for.
    pub(crate) query: String,
    pub(crate) pull: Option<Pull>,
    pub(crate) pointed: Option<Item>,
    source: Box<dyn Source>,
    rows: Shown,
    chosen: Option<ThingId>,
    /// The fields that were drawn last, and which of them were off.
    drawn: Vec<(FieldId, bool)>,
    /// The field that is being edited.
    open: Option<FieldId>,
    /// The one that waits behind the settings.
    behind: Option<FieldId>,
    press: Option<Press>,
    /// Why the level is not in the hand any more, if somebody else has ended that.
    taken: Option<String>,
    /// The drawing has to be brought up to date once the engine has done the rest.
    late: bool,
    /// What was noted last of a device that went.
    went: Option<Went>,
    /// The numbers of the requests that were under way last.
    begun: [Option<u32>; 4],
    ms: u64,
    /// Labels for sentences that are made when they are drawn.
    rest: Label,
    help_level: Label,
    help_plays: Label,
    help_route: Label,
}

impl Texts for Audio {
    fn text(&self, label: Label) -> String {
        if label == self.rest {
            self.at_rest()
        } else if label == self.help_level {
            self.voice().level_help(self.open == Some(LEVEL))
        } else if label == self.help_plays {
            let help = || self.voice().plays_help();
            self.pointed_seat().unwrap_or_else(help)
        } else if label == self.help_route {
            let help = || self.voice().route_help();
            self.pointed_seat().unwrap_or_else(help)
        } else {
            self.words.text(label)
        }
    }
    fn title(&self) -> String {
        self.words.say("Audio")
    }
}

/// What a request is about, if it can be begun at all.
fn is_refused(turn: &Turn) -> bool {
    matches!(turn.says.last(), Some(Word::Why(_)))
}

/// The words of the kit for where the hand is.
fn over(grip: Grip) -> Over {
    Over {
        x: grip.point.x,
        width: grip.point.width,
        y: grip.y,
        beyond: grip.beyond,
        picture: grip.picture,
    }
}

impl Audio {
    /// The panel, which has heard nothing yet. `instead` has other words for its own.
    pub fn new(source: Box<dyn Source>, instead: Instead) -> Self {
        let mut words = Words::new(instead);
        let [rest, help_level, help_plays, help_route] = [
            "the sentence at rest",
            "the help of the level",
            "the help of the programs",
            "the help of the places",
        ]
        .map(|it| words.keep(it.into()));
        let utc = source.utc(0);
        let mut model = Model::new(Now { ms: 0, utc });
        model.take_names(crate::said::taken(&words));
        Self {
            model,
            words,
            notes: Vec::new(),
            seen: Cell::default(),
            state: NEW,
            query: String::new(),
            pull: None,
            pointed: None,
            source,
            rows: Vec::new(),
            chosen: None,
            drawn: Vec::new(),
            open: None,
            behind: None,
            press: None,
            taken: None,
            late: false,
            went: None,
            begun: [None; 4],
            ms: 0,
            rest,
            help_level,
            help_plays,
            help_route,
        }
    }

    /// The panel's fixed facts.
    pub fn facts() -> Panel {
        let states = [MAIN, NEW, DOWN, NOTHING, PREFS];
        let states = states.into_iter().map(|id| StateFacts {
            id,
            settings: id == PREFS,
            service: false,
            laid_over: None,
            alone: id == DOWN,
            stay: id == PREFS,
            any: false,
            in_search: id == NOTHING,
        });
        Panel {
            states: states.collect(),
            nothing: Some(NOTHING),
            // Everything is read while all stays usable: nothing changes but the line at
            // the bottom.
            refresh: None,
            log: None,
            log_tab: Some(MESSAGES),
            only: None,
            ranked: false,
            single: false,
            stays: true,
            hides: false,
            retry: 'r' as u32,
        }
    }

    pub(crate) fn voice(&self) -> Voice<'_> {
        Voice {
            words: &self.words,
            model: &self.model,
        }
    }

    /// Now, by both clocks.
    pub(crate) fn now(&self) -> Now {
        Now {
            ms: self.ms,
            utc: self.source.utc(self.ms),
        }
    }

    /// The state that shows the record as it is.
    pub(crate) fn home(&self) -> StateId {
        match self.model.stage() {
            Stage::New => NEW,
            Stage::Down => DOWN,
            Stage::Things => MAIN,
        }
    }

    /// The thing that a page is about, if there is one.
    pub(crate) fn here(&self, state: StateId) -> Option<&Thing> {
        match state {
            NOTHING => None,
            _ if self.home() == MAIN => self.model.this(),
            _ => None,
        }
    }

    // ---- The seats ----

    /// What the picture of the chosen thing is about.
    pub(crate) fn about(&self) -> About {
        match self.model.this().map(|it| it.told.kind) {
            Some(Kind::Microphone) => About::Microphone,
            Some(Kind::Program) => About::Program,
            _ => About::Output,
        }
    }

    /// Everything that has a seat, whether it is seen or not.
    pub(crate) fn items(&self) -> Vec<Item> {
        match self.model.this() {
            // Today's daemon knows no programs.
            _ if !self.model.whole => Vec::new(),
            Some(thing) if thing.told.kind == Kind::Program && !thing.told.plays => Vec::new(),
            Some(thing) if thing.told.kind == Kind::Program => {
                let goals = self.model.goals(thing.id).into_iter();
                goals.map(Item::Goal).collect()
            }
            _ => self.model.beside().into_iter().map(Item::Program).collect(),
        }
    }

    /// The one that has to be seen.
    pub(crate) fn marked(&self) -> Option<Item> {
        let goal = || self.model.aim.map(Item::Goal);
        self.model.look.map(Item::Program).or_else(goal)
    }

    /// Those that are seen.
    pub(crate) fn window(&self) -> (Vec<Item>, Window) {
        let items = self.items();
        let marked = self.marked();
        let at = marked.and_then(|it| items.iter().position(|item| *item == it));
        let window = window(items.len(), self.model.from, at);
        (items, window)
    }

    /// The window stays where it is until the marker leaves it.
    fn settle_window(&mut self) {
        self.model.from = self.window().1.from;
    }

    /// A picture that is about something new begins where the marker would be.
    fn begin_window(&mut self) {
        let goes = self.model.this().map(|it| Item::Goal(self.model.goes(it)));
        let items = self.items();
        let at = goes.and_then(|goes| items.iter().position(|it| *it == goes));
        self.model.from = window(items.len(), 0, at).from;
    }

    /// Where the hand is on a column that may be drawn smaller, as a place of the whole
    /// picture, and what is there.
    fn under(&self, grip: Over) -> (Spot, Under) {
        let (_, left, wide) = self.about().column();
        let by = (grip.width as f32 / wide).max(0.1);
        let (x, y) = (grip.x as f32 / by, grip.y as f32 / by);
        let (_, window) = self.window();
        let on = (0. ..=wide).contains(&x);
        let seat = flow::seat_at(window.shown, y, MIDDLE - TOP);
        let under = match (seat, flow::count_at(y)) {
            _ if !on => Under::Nothing,
            (Some(at), _) => Under::Seat(window.from + at),
            (_, Some(false)) if window.from > 0 => Under::Count(false),
            (_, Some(true)) if window.after > 0 => Under::Count(true),
            _ => Under::Nothing,
        };
        ((left + x, TOP + y), under)
    }

    /// What there is to say of the seat under the pointer.
    fn pointed_seat(&self) -> Option<String> {
        Some(match self.pointed? {
            Item::Program(id) => self.voice().beside(id),
            Item::Goal(goal) => self.voice().goal(goal),
        })
    }

    /// The pointer is over a picture, or over none. Says whether that is seen.
    pub(crate) fn points(&mut self, over: Option<(FieldId, Over)>) -> bool {
        let was = self.pointed;
        self.pointed = match over {
            Some((PLAYS | ROUTE, grip)) => match self.under(grip).1 {
                Under::Seat(at) => self.items().get(at).copied(),
                _ => None,
            },
            _ => None,
        };
        was != self.pointed
    }

    /// The sentence while there is nothing else to say.
    fn at_rest(&self) -> String {
        if let Some(says) = self.pointed_seat() {
            return says;
        }
        let bottom = self.model.bottom();
        if self.state == NOTHING && bottom.colour() == Colour::Plain {
            return self.words.fill("Nothing found for {}", &[&self.query]);
        }
        self.voice().bottom(bottom)
    }

    // ---- What the engine is told ----

    fn row_of(&self, thing: &Thing) -> Row {
        let told = &thing.told;
        let model = &self.model;
        let goal = told.goal.as_ref().map(|it| string(&it.name));
        let text = [
            string(&told.name),
            string(&told.full),
            self.words.say(link(told.link)),
            goal.unwrap_or_default(),
        ];
        let used = model.is_used(thing.id);
        let muted = told.muted == Some(true);
        let gate = match model.gate(thing.id) {
            _ if told.kind != Kind::Microphone => "",
            audio_core::gate::Gate::Open => "open",
            audio_core::gate::Gate::Shut => "shut muted",
            audio_core::gate::Gate::Unsure => "open shut not confirmed",
        };
        let is = |yes: bool, words: &'static str| if yes { words } else { "" };
        let program = told.kind == Kind::Program;
        let stays = model.pin(thing) != Pin::None;
        let all = [
            match told.kind {
                Kind::Output => "output speaker",
                Kind::Microphone => "microphone input",
                Kind::Program => "program app",
            },
            gate,
            is(used, "in use"),
            is(muted && gate.is_empty(), "muted"),
            is(told.empty, "empty socket nothing plugged in"),
            is(told.paused, "paused"),
            is(told.call, "call quality"),
            is(program && told.plays && stays, "stays"),
            is(program && told.plays && !stays, "follows"),
            is(told.listens, "listens"),
            is(
                told.kind == Kind::Output && told.pair.is_some(),
                "microphone",
            ),
        ];
        let words: Vec<_> = all.iter().map(|it| self.words.say(it)).collect();
        let name = folded_letters(&string(&told.name));
        Row {
            id: RowId(thing.id.0),
            name,
            text: folded_letters(&text.join(" ")),
            words: (words.iter())
                .flat_map(|it| it.split_whitespace())
                .map(folded_letters)
                .collect(),
            kinds: Vec::new(),
            away: false,
            helper: false,
            allowed: true,
            leads_to: Some(MAIN),
            enter: None,
            heading: match told.kind {
                // The two rows of today's daemon need no headings.
                _ if !model.whole => 0,
                Kind::Output => 0,
                Kind::Microphone => 1,
                Kind::Program => 2,
            },
            place: 0,
            hidden: false,
        }
    }

    /// The rows there are, those that nothing finds included.
    fn make_rows(&self) -> Vec<Row> {
        if self.home() != MAIN {
            return Vec::new();
        }
        let listed = self.model.things.iter();
        let listed = listed.filter(|it| self.model.is_listed(it));
        listed.map(|it| self.row_of(it)).collect()
    }

    fn shown(rows: &[Row]) -> Shown {
        rows.iter().map(|row| (row.id.0, row.heading)).collect()
    }

    /// Why the core says no, but not because something else is under way: that passes, and
    /// a switch that dims for a second only flickers. A press says why.
    pub(crate) fn long_why(&self, wish: Wish) -> Option<Why> {
        self.model.why(wish).filter(|why| match why {
            Why::Busy | Why::Ahead | Why::Turning | Why::Reading | Why::Shutting => false,
            Why::Down => self.home() != MAIN,
            _ => true,
        })
    }

    /// The same, for a label.
    fn why_for_long(&mut self, wish: Wish) -> Option<Label> {
        let why = self.long_why(wish)?;
        let why = self.voice().why(why);
        Some(self.words.keep_reason(why))
    }

    fn see(&mut self, state: StateId) -> View {
        let home = self.home();
        let settings = state == PREFS;
        let bare = self.here(state).is_none() && !settings;
        let rows = if state == NOTHING {
            Vec::new()
        } else {
            self.make_rows()
        };
        let mut view = View {
            // The panel opens as a list; the page is one key away.
            shape: if settings { Shape::Open } else { Shape::Narrow },
            has_page: true,
            search: Some(SearchBox {
                asleep: false,
                why: None,
                text: Vec::new(),
            }),
            rows,
            selected: self.model.chosen.map(|it| RowId(it.0)),
            no_selection: bare,
            fields: Vec::new(),
            commands: Vec::new(),
            tabs: Vec::new(),
            open_tab: None,
            question: None,
            countdown: None,
            bar: self.bar(),
            // What is in the hand belongs to a thing.
            context: self.model.chosen.map(|it| it.0).filter(|_| !settings),
            homes: Homes {
                after_settings: Some(home),
                after_nothing: Some(home),
            },
            start_on: None,
        };
        self.everywhere(&mut view);
        if settings {
            self.settings(&mut view);
        } else {
            self.page(state, &mut view);
            if !bare {
                view.fields = self.fields();
            }
        }
        view
    }

    fn bar(&self) -> Bar {
        let bottom = self.model.bottom();
        let colour = bottom.colour();
        Bar {
            says: self.rest,
            at_rest: true,
            tone: match colour {
                Colour::Plain => Tone::Plain,
                Colour::Busy => Tone::Busy,
                Colour::Warn => Tone::Warn,
                Colour::Bad => Tone::Err,
            },
            holds: matches!(colour, Colour::Busy | Colour::Bad)
                || matches!(bottom, Bottom::UnsureGate(_) | Bottom::UnsureLevel(..)),
            runs: colour == Colour::Busy,
            told: false,
            look: Look {
                asleep: false,
                why: None,
                goto: None,
            },
            own_keys: false,
        }
    }

    /// The line over the list, and the keys that work in every state.
    fn everywhere(&mut self, view: &mut View) {
        let gate = self.why_for_long(Wish::Gate);
        let check = self.why_for_long(Wish::Check);
        let name = self.voice().gate();
        let w = &mut self.words;
        let name = w.keep(name);
        view.commands.extend([
            command(w, LOOK, Chord::F(5), Place::Top, "Read the devices again").role(Role::Look),
            named(GATE, alt('w'), Place::Top, name).asleep(gate),
            command(w, GEAR, Chord::AltEnter, Place::Top, "Sound settings").role(Role::Settings),
            // It stands in the line at the bottom, while there is something to check.
            command(w, CHECK, alt('k'), Place::Bar, "check").asleep(check),
        ]);
    }

    /// What the large button is about.
    pub(crate) fn main(&self) -> Option<(Wish, String)> {
        let thing = self.here(self.state)?;
        let name = [&self.voice().name(thing.id)[..]];
        Some(match thing.told.kind {
            Kind::Program => (Wish::Send, self.words.fill("Send {} elsewhere", &name)),
            _ if self.model.is_used(thing.id) => {
                (Wish::Level, self.words.fill("Set the level of {}", &name))
            }
            Kind::Output => (Wish::Use, self.words.fill("Play on {}", &name)),
            Kind::Microphone => (Wish::Use, self.words.fill("Listen with {}", &name)),
        })
    }

    /// The commands of a page, or of what stands in its place.
    fn page(&mut self, state: StateId, view: &mut View) {
        let page = Place::Page;
        let down = self.home() == DOWN;
        let nothing = state == NOTHING && !down;
        let none = match (down, self.here(state).is_none()) {
            (true, _) => Some(because!("The sound service does not answer")),
            (_, true) => Some(because!("Nothing is selected")),
            _ => None,
        };
        let none = none.map(|because| self.words.why(because));
        if nothing {
            let mut clear = command(
                &mut self.words,
                CLEAR,
                Chord::None,
                page,
                "Clear the search",
            )
            .role(Role::ClearSearch)
            .main();
            clear.on_esc = true;
            view.commands.push(clear);
        } else {
            let go = match self.main() {
                Some((_, name)) => self.words.keep(name),
                None if down => self.words.label("Ask the sound service again"),
                None => self.words.label("Read the devices again"),
            };
            // Never asleep: in the list Enter opens the page in any case.
            view.commands.push(named(GO, Chord::None, page, go).main());
        }
        let why = |it: &mut Self, wish| none.or_else(|| it.why_for_long(wish));
        let (uses, level, send) = (
            why(self, Wish::Use),
            why(self, Wish::Level),
            why(self, Wish::Send),
        );
        let (quieter, louder, mute) = (
            why(self, Wish::Quieter),
            why(self, Wish::Louder),
            why(self, Wish::Mute),
        );
        let bluetooth = why(self, Wish::Bluetooth);
        // The way back to music quality is not about the chosen thing.
        let music = none
            .filter(|_| down)
            .or_else(|| self.why_for_long(Wish::Music));
        let music_name = self.voice().music();
        let thing = self.here(state);
        let name = thing.map(|it| self.voice().name(it.id)).unwrap_or_default();
        let is_muted = thing.is_some_and(|it| it.told.muted == Some(true));
        let is_output = thing.is_some_and(|it| it.told.kind == Kind::Output);
        let name = [&name[..]];
        let w = &mut self.words;
        let of = |w: &mut Words, id, key, sentence: &str| {
            let label = w.sentence(sentence, &name);
            named(id, alt(key), page, label)
        };
        let mute_name = if is_muted {
            "{} sounds again"
        } else {
            "Mute {}"
        };
        let use_name = if is_output {
            "Play on {}"
        } else {
            "Listen with {}"
        };
        let mut direct = [
            of(w, USE, 'o', use_name).asleep(uses),
            of(w, TAKE, 't', "Set the level of {}").asleep(level),
            of(w, SEND, 'e', "Send {} elsewhere").asleep(send),
            command(w, AGAIN, alt('r'), page, "Read the devices again"),
            of(w, BLUETOOTH, 'b', "{} in Bluetooth").asleep(bluetooth),
        ];
        for command in &mut direct {
            command.direct = true;
        }
        let music_name = w.keep(music_name);
        // In the order of the buttons.
        let [uses, take, send, again, bluetooth] = direct;
        view.commands.extend([
            uses,
            take,
            send,
            again,
            of(w, QUIETER, 'q', "{} quieter by 5%").asleep(quieter),
            of(w, LOUDER, 'l', "{} louder by 5%").asleep(louder),
            of(w, MUTE, 'u', mute_name).asleep(mute),
            bluetooth,
            named(MUSIC, alt('n'), page, music_name).asleep(music),
        ]);
        view.tabs = vec![tab(w, SOUND, Chord::None, "Sound", none)];
        view.open_tab = Some(SOUND);
    }

    /// Is this switch on? A change that is under way shows what it leads to.
    fn stands(&self, field: FieldId) -> Option<bool> {
        let doing = self.model.errand.as_ref().map(|it| it.doing);
        if field == HEARD {
            let id = self.model.chosen?;
            return match doing {
                Some(Doing::Muting(which, muted)) if which == id => Some(!muted),
                _ => self.model.muted(id).map(|it| !it),
            };
        }
        if field == SOCKETS {
            return Some(self.model.sockets);
        }
        let setting = setting_of(field)?;
        match doing {
            Some(Doing::Setting(which, on)) if which == setting => Some(on),
            _ => self.model.setting(setting),
        }
    }

    /// The fields on the picture. That of the level is the first and the column the
    /// second: the hand on one of them knows it by its place in this list.
    pub(crate) fn fields(&mut self) -> Vec<Field> {
        let Some(thing) = self.model.this() else {
            return Vec::new();
        };
        let (id, kind) = (thing.id, thing.told.kind);
        let has_column = !self.items().is_empty();
        let name = self.voice().name(id);
        let level_off = self.why_for_long(Wish::Level);
        let send_off = self.why_for_long(Wish::Send);
        let mute_off = self.why_for_long(Wish::Mute);
        let heard = self.stands(HEARD);
        let values = [LEVEL, PLAYS, ROUTE].map(|it| self.rests_at(it));
        let kept = self.model.level(id).map(|it| it.to_string());
        let (help_level, help_plays, help_route) =
            (self.help_level, self.help_plays, self.help_route);
        let [level, plays, route] = values;
        let w = &mut self.words;
        let zone = Zone::Tab(SOUND);
        let of = [&name[..]];
        let mut picture = |id, sentence: &str, value: String, does: &str, help, along| {
            let control = Control::Own {
                value: letters(&value),
                editing: 0,
                up_down: true,
                left_right: along,
                said: None,
            };
            let mut it = field(w, id, "", zone, control);
            it.name = w.sentence(sentence, &of);
            it.help = Some(help);
            it.does = Some(w.label(does));
            it.acts = true;
            // Tab keeps a level. Past the other two it does nothing: to keep those would send
            // a program somewhere, or open the page of one.
            it.tab_keeps = id == LEVEL;
            it
        };
        let mut all =
            vec![picture(LEVEL, "Level of {}", level, "keep", help_level, true).off(level_off)];
        if has_column && kind == Kind::Program {
            let route = picture(ROUTE, "Where {} plays", route, "send", help_route, false);
            all.push(route.off(send_off));
        } else if has_column {
            let of = match kind {
                Kind::Microphone => "Who listens, beside {}",
                _ => "What plays, beside {}",
            };
            all.push(picture(PLAYS, of, plays, "go there", help_plays, false));
        }
        if kind != Kind::Microphone {
            let mut it = field(w, HEARD, "", zone, switch(heard == Some(true))).off(mute_off);
            it.name = w.sentence("Sound of {}", &of);
            it.mixed = heard.is_none();
            it.acts = true;
            it.help = Some(match (heard, kept) {
                (Some(true), _) if kind == Kind::Output => {
                    w.label("On · off mutes everything here")
                }
                (Some(true), _) => w.label("On · off mutes only this program"),
                (Some(false), Some(level)) => w.sentence("Muted · keeps its {}%", &[&level]),
                (Some(false), None) => w.label("Muted"),
                (None, _) => w.label("Not known whether it is muted"),
            });
            all.push(it);
        }
        all
    }

    /// What a picture shows, in words: what the hand has done, also if it still waits.
    fn value(&self, id: FieldId) -> String {
        let model = &self.model;
        let waits = |of| model.hand.filter(|it| it.id == of)?.typed;
        let level = |of| waits(of).or_else(|| model.level(of));
        self.value_of(id, level, model.look, model.aim)
    }

    /// What a picture is drawn with, and what Escape gives: not what the hand has done. The
    /// engine would take that for news of the field, see "News for an open edit" in
    /// `ENGINE.md`. It is told of it as what was typed, see `truth`.
    fn rests_at(&self, id: FieldId) -> String {
        let model = &self.model;
        let hand = model.hand;
        let level = |of| match hand.filter(|it| it.id == of) {
            Some(hand) => Some(hand.was),
            None => model.level(of),
        };
        self.value_of(id, level, None, None)
    }

    fn value_of(
        &self,
        id: FieldId,
        level: impl Fn(ThingId) -> Option<u32>,
        look: Option<ThingId>,
        aim: Option<Goes>,
    ) -> String {
        let voice = self.voice();
        let Some(thing) = self.model.this() else {
            return String::new();
        };
        match id {
            LEVEL => match level(thing.id) {
                Some(level) => format!("{level}%"),
                None => self.words.say("Not known"),
            },
            PLAYS => look.map(|it| voice.name(it)).unwrap_or_default(),
            _ => match aim.unwrap_or(self.model.goes(thing)) {
                Goes::Follows => self.words.say("Follows"),
                Goes::To(id) => voice.name(id),
                Goes::Away => {
                    let goal = thing.told.goal.as_ref();
                    goal.map_or_else(String::new, |it| string(&it.name))
                }
            },
        }
    }

    fn settings(&mut self, view: &mut View) {
        let settings = SETTINGS.map(|(id, setting)| {
            let is = self.stands(id);
            let off = self.why_for_long(Wish::Set(setting, is != Some(true)));
            (id, setting, is, off)
        });
        let sockets = self.model.sockets;
        let whole = self.model.whole || self.home() != MAIN;
        let not_yet = (!whole).then(|| self.voice().why(Why::NotYet));
        let w = &mut self.words;
        let not_yet = not_yet.map(|it| w.keep_reason(it));
        view.tabs = vec![
            tab(w, GENERAL, Chord::None, "General", None),
            tab(w, MESSAGES, Chord::F(1), "Messages", None),
        ];
        view.open_tab = Some(GENERAL);
        view.fields = (settings.into_iter())
            .map(|(id, setting, is, off)| {
                let name = crate::said::setting(setting);
                let on = switch(is == Some(true));
                let mut it = field(w, id, name, Zone::Tab(GENERAL), on)
                    .off(off)
                    .help(w, setting_help(setting, is));
                it.mixed = is.is_none();
                it.acts = true;
                it
            })
            .collect();
        let zone = Zone::Tab(GENERAL);
        let mut it = field(w, SOCKETS, "Show empty sockets", zone, switch(sockets))
            .off(not_yet)
            .help(w, "Grey, after the others of their kind");
        it.acts = true;
        view.fields.push(it);
    }

    // ---- What happens ----

    /// Sends what is asked, and keeps what is said. Gives back the last of that.
    fn sends(&mut self, turn: Turn) -> Option<(String, Tone)> {
        let mut last = None;
        let said = self.voice().turn(&turn);
        for (word, (text, tone)) in turn.says.iter().zip(said) {
            self.note(&text, tone);
            if matches!(word, Word::LevelElsewhere { .. } | Word::MutedElsewhere(_)) {
                self.taken = Some(text.clone());
            }
            // That one is a state of its own.
            last = (!matches!(word, Word::Gone)).then_some((text, tone));
        }
        for ask in turn.asks {
            self.source.ask(self.ms, ask);
        }
        last
    }

    /// What is under way, by the numbers of the requests.
    fn under_way(&self) -> [Option<u32>; 4] {
        let model = &self.model;
        let wait = model.chosen.filter(|id| !model.is_held(*id));
        [
            model.errand.as_ref().map(|it| it.ask),
            model.turning.map(|it| it.ask),
            model.reading.map(|it| it.ask),
            wait.and_then(|id| model.wait(id)).map(|it| it.ask),
        ]
    }

    /// Everything goes this way: sends what is asked, brings the engine's drawing up to
    /// the record, and says what there is to say.
    fn after(&mut self, turns: Vec<Turn>) -> Vec<Act> {
        let says = self.does(turns);
        let mut acts = self.redrawn();
        acts.extend(says);
        acts
    }

    /// The same, for something that happens on the way to something else: a press that
    /// closes a picture often is a command, a switch or a row as well. The engine takes the
    /// answer to that before this one, which would then show what was. So the drawing
    /// waits: the value of a field comes back as a change when everything else is done.
    fn later(&mut self, field: FieldId, turn: Turn) -> Vec<Act> {
        let says = self.does(vec![turn]);
        self.late = true;
        let value = Value::Own(letters(&self.value(field)));
        says.into_iter().chain([Act::Put(field, value)]).collect()
    }

    /// Sends what is asked, and keeps what is said. The last of that is for the line at
    /// the bottom.
    fn does(&mut self, turns: Vec<Turn>) -> Option<Act> {
        let mut last = None;
        for turn in turns {
            let is_quiet = turn.says.is_empty();
            let said = self.sends(turn);
            if !is_quiet {
                last = said;
            }
        }
        let mut says = last.map(|(text, tone)| {
            let label = self.words.keep(text);
            Act::Say(Said::Own(label), tone, None)
        });
        let under_way = self.under_way();
        let new = |(now, was): (&Option<u32>, &Option<u32>)| now.is_some() && now != was;
        if says.is_none() && under_way.iter().zip(&self.begun).any(new) {
            // Whatever was said last is over: the line says what is under way.
            says = Some(Act::Say(Said::Own(self.rest), Tone::Busy, Some(1)));
        }
        self.begun = under_way;
        if self.model.went != self.went {
            self.went = self.model.went.clone();
            if let Some(went) = &self.went {
                let went = self.voice().went(went);
                self.note(went.text(), Tone::Warn);
                if self.model.bottom() == Bottom::Went {
                    says = Some(Act::Say(Said::Own(self.rest), Tone::Warn, Some(1)));
                }
            }
        }
        says
    }

    /// Keeps a message for the second tab of the settings.
    pub(crate) fn note(&mut self, text: &str, tone: Tone) {
        // The same refusal again is no news.
        let again = |it: &Note| tone == Tone::Why && it.text == text;
        if self.notes.last().is_some_and(again) {
            return;
        }
        if self.notes.len() == KEPT {
            self.notes.remove(0);
        }
        self.notes.push(Note {
            minute: self.source.minute(self.ms),
            tone,
            text: text.into(),
        });
    }

    fn say(&mut self, text: &str, tone: Tone) -> Act {
        let text = self.words.say(text);
        self.say_as_is(text, tone)
    }

    fn say_as_is(&mut self, text: String, tone: Tone) -> Act {
        self.note(&text, tone);
        Act::Say(Said::Own(self.words.keep(text)), tone, None)
    }

    /// Is what this field holds gone?
    fn is_lost(&self, field: FieldId) -> bool {
        match field {
            LEVEL => self.model.hand.is_none(),
            PLAYS => self.model.look.is_none(),
            ROUTE => self.model.aim.is_none(),
            _ => false,
        }
    }

    /// The hand holds nothing of a page that is not there any more, nor a program that has
    /// no seat on it.
    fn empty_hand(&mut self) {
        if self.press.is_some_and(|it| it.thing != self.model.chosen) {
            (self.press, self.pull) = (None, None);
        }
        let items = self.items();
        self.pointed = self.pointed.filter(|it| items.contains(it));
        let Some(mut pull) = self.pull else {
            return;
        };
        let seat = items
            .iter()
            .position(|it| *it == Item::Program(pull.program));
        self.pull = seat.map(|seat| {
            // The seats may have moved.
            let (_, window) = self.window();
            if let Some(at) = seat
                .checked_sub(window.from)
                .filter(|at| *at < window.shown)
            {
                pull.from = end_of(About::Output, window.shown, at);
            }
            pull
        });
        if self.pull.is_none() {
            self.model.look = None;
        }
    }

    /// Closes a field whose thing has gone, also while the hand is on it.
    fn closes(&mut self) -> Option<Act> {
        if self.state == PREFS {
            let behind = self.behind?;
            return self.is_lost(behind).then(|| {
                self.behind = None;
                Act::Forget
            });
        }
        let open = self.open?;
        self.is_lost(open).then(|| {
            (self.press, self.pull) = (None, None);
            Act::Save
        })
    }

    /// What the engine must be told so that it shows the record as it is.
    fn redrawn(&mut self) -> Vec<Act> {
        self.empty_hand();
        self.settle_window();
        let mut acts = Vec::new();
        let home = self.home();
        let moved = self.model.chosen != self.chosen;
        if moved {
            self.pointed = None;
        }
        let stays = match self.state {
            PREFS => true,
            NOTHING => home == MAIN,
            _ => false,
        };
        let rows = self.make_rows();
        let shown = Self::shown(&rows);
        let changed = shown != self.rows;
        if moved && let Some(id) = self.model.chosen {
            acts.push(Act::Keep(RowId(id.0)));
        }
        acts.extend(self.closes());
        let view = self.see(self.state);
        let fields = fields_of(&view);
        let seen = self.seen.get();
        // The engine leaves the field with the marker as it was drawn. What the hand holds
        // is called anew once the hand lets go.
        let marked = view.fields.iter().find(|it| Some(it.id) == seen.field);
        let renamed =
            self.open.is_none() && marked.is_some_and(|it| seen.called != Some(called(it)));
        if !stays && (self.state != home || moved || fields != self.drawn || renamed) {
            // Not `Show`: that would take the marker out of the search.
            acts.push(Act::Go(Goto::State(home)));
            if !moved
                && self.state == home
                && self.open.is_none()
                && seen.focus == Some(Focus::Field)
                && let Some(field) = seen.field
                && fields.contains(&(field, false))
            {
                acts.push(Act::Edit(field, false));
            }
            return acts;
        }
        if changed && self.state != NOTHING {
            acts.push(Act::Rows(rows));
        }
        self.rows = shown;
        acts.push(Act::Homes(view.homes));
        acts.push(Act::Follow(Box::new(view), true));
        if self.state == NOTHING && changed {
            acts.push(Act::Again);
        }
        acts.extend(self.truth());
        acts
    }

    /// The values that the record decides. The engine leaves the marked field as the
    /// hand has set it. They come after the drawing, which has what Escape gives.
    fn truth(&self) -> Vec<Act> {
        let put = |id| {
            let on = self.stands(id)?;
            Some(Act::Put(id, Value::Switch(on)))
        };
        if self.state == PREFS {
            let all = SETTINGS.iter().map(|(id, _)| *id).chain([SOCKETS]);
            return all.filter_map(put).collect();
        }
        if self.here(self.state).is_none() {
            return Vec::new();
        }
        let own = |id| Act::Put(id, Value::Own(letters(&self.value(id))));
        let own = [LEVEL, PLAYS, ROUTE].map(own);
        own.into_iter().chain(put(HEARD)).collect()
    }

    /// Does what the owner wants, or says why not.
    pub(crate) fn wish(&mut self, wish: Wish) -> Vec<Act> {
        let turn = self.model.wish(self.now(), wish);
        self.after(vec![turn])
    }

    /// The daemon has told something.
    pub(crate) fn hears(&mut self, news: &News) -> Vec<Act> {
        let turn = self.model.hear(self.now(), news);
        self.after(vec![turn])
    }

    /// The panel is opened: with the output in use chosen, and as a list.
    pub(crate) fn opens(&mut self) -> Vec<Act> {
        let turn = self.model.open(self.now());
        (self.pull, self.press, self.pointed) = (None, None, None);
        self.taken = None;
        let mut acts = self.after(vec![turn]);
        // The rows may have another order, which is only seen in a new drawing.
        let home = self.home();
        acts.extend([Act::Reset, Act::Show(home), Act::Fold(true)]);
        acts
    }

    /// Opens a picture for the keys, if there is something to do with it.
    fn take(&mut self, field: FieldId) -> Vec<Act> {
        let wish = if field == ROUTE {
            Wish::Send
        } else {
            Wish::Level
        };
        let turn = self.model.may(self.now(), wish);
        let refused = is_refused(&turn);
        let mut acts = self.after(vec![turn]);
        if !refused && self.open != Some(field) {
            acts.extend([Act::Fold(false), Act::Edit(field, true)]);
        }
        acts
    }

    /// The large button, which is what Enter does in the list.
    fn go(&mut self, engine: &Engine) -> Vec<Act> {
        let Some((wish, _)) = self.main() else {
            return self.wish(Wish::Read);
        };
        if !engine.page_seen() {
            return self.to_the_list(engine);
        }
        match wish {
            Wish::Send => self.take(ROUTE),
            Wish::Level => self.take(LEVEL),
            wish => self.wish(wish),
        }
    }

    /// Opens the page and moves the marker from the search to the list. The engine has no
    /// act for that; opening a tab puts the marker there if it is on a field.
    fn to_the_list(&self, engine: &Engine) -> Vec<Act> {
        let mut acts = vec![Act::Fold(false)];
        if engine.focus() == Focus::Search {
            let field = engine.view().fields.first();
            acts.extend(field.map(|it| Act::Edit(it.id, false)));
            acts.push(Act::Tab(SOUND));
        }
        acts
    }

    /// What is asked for by a press on this button, see [`Looks::asks`]. Whoever has pressed for
    /// something knows what the button does once that is done, so that is counted as done. But
    /// what ends in asking for nothing is only counted when it is told: if it is refused, the
    /// button still asks for the same, and may be pressed again at once.
    fn press_would_ask(&self, id: CommandId) -> String {
        let model = &self.model;
        let Some(thing) = model.this() else {
            return String::new();
        };
        let (id_of, kind) = (thing.id, thing.told.kind);
        let begun = match model.errand.as_ref().map(|it| it.doing) {
            Some(Doing::Using(id) | Doing::Music(id)) => Some(id),
            _ => None,
        };
        let begun_of = |kind| begun.filter(|id| model.kind(*id) == Some(kind));
        let muted = || self.stands(HEARD) == Some(false) && kind != Kind::Microphone;
        match id {
            // For a program it opens the picture, and for what is in use too.
            GO | USE if kind != Kind::Program => {
                if model.is_used(id_of) && begun_of(kind).is_none() {
                    String::new()
                } else {
                    format!("use {id_of:?}")
                }
            }
            MUTE => format!("mute {id_of:?}: {}", !muted()),
            QUIETER | LOUDER => format!("move {id_of:?}, sounds again: {}", muted()),
            GATE => {
                let used = begun_of(Kind::Microphone);
                // To shut them does no harm at any time.
                if model.is_to_shut() && model.turning.is_none() && used.is_none() {
                    String::new()
                } else {
                    format!("open {:?}", used.or(model.microphone))
                }
            }
            MUSIC => {
                let to = model.in_call().and_then(|it| model.other_microphone(it));
                to.map_or_else(String::new, |to| format!("use {to:?}"))
            }
            _ => String::new(),
        }
    }

    /// What a press or a key on this would ask for, see [`Looks::asks`].
    pub(crate) fn would_ask(&self, meant: Meant) -> String {
        match meant {
            Meant::Button(id) => self.press_would_ask(id),
            Meant::Field(LEVEL) => {
                let of = self.model.chosen;
                format!("the level of {of:?}, open: {}", self.open == Some(LEVEL))
            }
            _ => String::new(),
        }
    }

    /// A press or a key came too late for what it was meant for, see [`Looks::lost`].
    pub(crate) fn came_late(&mut self, meant: Meant) -> Option<Vec<Act>> {
        match meant {
            Meant::Button(id) => {
                let wish = match id {
                    MUTE => Some(Wish::Mute),
                    QUIETER => Some(Wish::Quieter),
                    LOUDER => Some(Wish::Louder),
                    GATE => Some(Wish::Gate),
                    _ => None,
                };
                let turn = self.model.press_was_late(self.now(), wish);
                let says = self.does(vec![turn])?;
                Some(vec![says])
            }
            // The keys had the level, and it is said once more why they have it no longer.
            Meant::Field(LEVEL) => {
                let text = self.taken.clone()?;
                let label = self.words.keep(text);
                Some(vec![Act::Say(Said::Own(label), Tone::Why, None)])
            }
            _ => None,
        }
    }

    /// The panel's part of a command.
    fn run(&mut self, id: CommandId, engine: &Engine) -> Vec<Act> {
        self.wish(match id {
            GO => return self.go(engine),
            TAKE => return self.take(LEVEL),
            SEND => return self.take(ROUTE),
            BLUETOOTH => return self.open_bluetooth(),
            GATE => Wish::Gate,
            USE => Wish::Use,
            AGAIN => Wish::Read,
            QUIETER => Wish::Quieter,
            LOUDER => Wish::Louder,
            MUTE => Wish::Mute,
            MUSIC => Wish::Music,
            CHECK => Wish::Check,
            _ => return Vec::new(),
        })
    }

    /// Opens the Bluetooth panel at the chosen device, or at the headset of a microphone.
    fn open_bluetooth(&mut self) -> Vec<Act> {
        let turn = self.model.may(self.now(), Wish::Bluetooth);
        let refused = is_refused(&turn);
        let mut acts = self.after(vec![turn]);
        let Some(thing) = self.model.this().filter(|_| !refused) else {
            return acts;
        };
        let headset = match thing.told.kind {
            Kind::Microphone => self.model.pair(thing),
            _ => None,
        };
        let thing = headset.and_then(|id| self.model.thing(id)).unwrap_or(thing);
        let (key, name) = (thing.told.key.clone(), self.voice().name(thing.id));
        acts.push(if self.source.open_bluetooth(key) {
            let text = self.words.fill("Bluetooth opens at {}", &[&name]);
            self.say_as_is(text, Tone::Plain)
        } else {
            self.say("There is no Bluetooth panel yet", Tone::Why)
        });
        acts
    }

    /// A field is to be saved. `held`: the pointer has not let go yet.
    fn saved(&mut self, id: FieldId, value: &Value, held: bool) -> Vec<Act> {
        self.press = None;
        let to = match value {
            Value::Switch(on) => Some(*on),
            _ => None,
        };
        if let (Some(setting), Some(on)) = (setting_of(id), to) {
            return self.wish(Wish::Set(setting, on));
        }
        if let (SOCKETS, Some(on)) = (id, to) {
            let turn = self.model.show_sockets(self.now(), on);
            return self.after(vec![turn]);
        }
        if id == HEARD {
            return match self.stands(HEARD) == to {
                true => self.truth(),
                false => self.wish(Wish::Mute),
            };
        }
        self.open = None;
        let now = self.now();
        let turn = match id {
            ROUTE => self.model.send_aim(now),
            // The pointer lets go, and a click may wait for another one. The engine has closed
            // the field by now. A key does not wait: it is what the click waits for.
            LEVEL if self.model.is_pulled() && !held => {
                let turn = self.model.lets_go(now);
                let waits = self.model.hand.is_some();
                let mut acts = self.after(vec![turn]);
                acts.extend(waits.then_some(Act::Edit(LEVEL, true)));
                return acts;
            }
            LEVEL => self.model.keep(now),
            _ => {
                let look = self.model.look.take();
                match (self.pull.take().filter(|it| it.moved), look) {
                    (Some(pull), _) if pull.is_over() => match self.model.chosen {
                        Some(output) => self.model.pull(now, pull.program, output),
                        None => Turn::nothing(),
                    },
                    (Some(_), _) => {
                        let mut acts = self.redrawn();
                        let text = "Let go beside it · nothing changed";
                        acts.push(self.say(text, Tone::Plain));
                        return acts;
                    }
                    (None, Some(id)) => {
                        let turn = self.model.choose(now, id);
                        self.begin_window();
                        turn
                    }
                    (None, None) => Turn::nothing(),
                }
            }
        };
        self.after(vec![turn])
    }

    /// What was in the hand is given back, and nothing is marked on the picture.
    fn empties(&mut self) -> Turn {
        (self.pull, self.press) = (None, None);
        (self.model.aim, self.model.look) = (None, None);
        self.model.give_back(self.now())
    }

    /// The hand is on a picture.
    fn dragged(&mut self, field: FieldId, grip: Grip, first: bool) -> Vec<Act> {
        let begins = Press {
            field,
            thing: self.model.chosen,
            holds: false,
        };
        let holds = Press {
            holds: true,
            ..begins
        };
        if first {
            self.press = Some(begins);
        } else if self.press != Some(holds) {
            return Vec::new();
        }
        let grip = over(grip);
        let mut acts = if field == LEVEL {
            self.dragged_level(grip, first)
        } else {
            self.dragged_seat(field, grip, first)
        };
        if first && self.press == Some(begins) {
            acts.push(Act::Stay);
        }
        acts
    }

    /// There is something in the hand.
    fn holds(&mut self) {
        if let Some(press) = &mut self.press {
            press.holds = true;
        }
    }

    fn dragged_level(&mut self, grip: Over, first: bool) -> Vec<Act> {
        let (_, width) = self.about().level();
        let (level, off) = kit::fan::under(width, grip);
        let touch = Some(Touch {
            level,
            off: off.round() as u32,
        });
        let now = self.now();
        let turn = if first {
            self.model.grab(now, touch)
        } else {
            self.model.drag(now, touch)
        };
        if first && self.model.is_pulled() {
            self.holds();
        }
        self.after(vec![turn])
    }

    fn dragged_seat(&mut self, field: FieldId, grip: Over, first: bool) -> Vec<Act> {
        let (at, under) = self.under(grip);
        if let Some(pull) = self.pull.as_mut().filter(|_| !first) {
            pull.at = at;
            pull.moved |= (at.0 - pull.begun.0).hypot(at.1 - pull.begun.1) > MOVED;
            return self.redrawn();
        }
        let item = match under {
            Under::Count(after) if first => {
                self.roll(after);
                return self.redrawn();
            }
            Under::Seat(seat) => self.items().get(seat).copied().map(|it| (seat, it)),
            _ => None,
        };
        if first && item.is_some() {
            self.holds();
        }
        match item {
            Some((seat, Item::Program(id))) if first && field == PLAYS => {
                self.model.look = Some(id);
                self.pull = self.can_pull(id).then(|| {
                    let (_, window) = self.window();
                    let from = end_of(About::Output, window.shown, seat - window.from);
                    Pull {
                        program: id,
                        from,
                        begun: at,
                        at,
                        moved: false,
                    }
                });
            }
            Some((_, Item::Goal(goal))) if goal != Goes::Away => self.model.aim = Some(goal),
            // Beside all places it goes where it went.
            _ if field == ROUTE => {
                self.model.aim = None;
                self.model.take_aim();
            }
            _ => return Vec::new(),
        }
        self.redrawn()
    }

    /// Can this program be pulled onto the output of the page?
    fn can_pull(&self, program: ThingId) -> bool {
        let model = &self.model;
        let (Some(output), Some(thing)) = (model.this(), model.thing(program)) else {
            return false;
        };
        output.told.kind == Kind::Output
            && model.goes(thing) != Goes::To(output.id)
            && model.places().contains(&output.id)
            && model.why_not(Wish::Send, program).is_none()
    }

    /// Those that are not seen come in, but for one that stays in sight. The marker goes
    /// with them.
    fn roll(&mut self, after: bool) {
        let (items, seen) = self.window();
        let by = SEATS - 1;
        let from = if after {
            (seen.from + by).min(items.len() - SEATS)
        } else {
            seen.from.saturating_sub(by)
        };
        self.model.from = from;
        let marked = if after { from } else { from + by };
        match items.get(marked) {
            Some(Item::Program(id)) => self.model.look = Some(*id),
            Some(Item::Goal(goal)) => self.model.aim = Some(*goal),
            None => {}
        }
    }

    /// A key for a picture.
    fn key(&mut self, field: FieldId, key: Key, shift: bool) -> Vec<Act> {
        let mut turn = Turn::nothing();
        match (field, walk_key(key), level_key(key, shift)) {
            (LEVEL, _, Some(key)) => turn = self.model.level_key(self.now(), key),
            (PLAYS, Some(by), _) => self.model.move_look(by),
            (ROUTE, Some(by), _) => self.model.move_aim(by),
            _ => return Vec::new(),
        }
        let mut acts = vec![Act::KeyUsed];
        acts.extend(self.after(vec![turn]));
        acts
    }

    /// A picture is open.
    fn opened(&mut self, id: FieldId) -> Vec<Act> {
        self.open = Some(id);
        (self.pointed, self.taken) = (None, None);
        let mut turn = Turn::nothing();
        match id {
            LEVEL => turn = self.model.take(self.now()),
            PLAYS if self.model.look.is_none() => {
                let (items, window) = self.window();
                if let Some(Item::Program(id)) = items.get(window.from) {
                    self.model.look = Some(*id);
                }
            }
            ROUTE => self.model.take_aim(),
            _ => {}
        }
        self.after(vec![turn])
    }
}

/// The fields of a view, and whether they are off.
fn fields_of(view: &View) -> Vec<(FieldId, bool)> {
    view.fields.iter().map(|it| (it.id, it.off)).collect()
}

/// The switches of the settings.
pub(crate) const SETTINGS: [(FieldId, Setting); 4] = [
    (CALLS, Setting::Calls),
    (PAUSE, Setting::Pause),
    (MUTE_BLUETOOTH, Setting::MuteBluetooth),
    (MUTE_UNPLUGGED, Setting::MuteUnplugged),
];

fn setting_of(field: FieldId) -> Option<Setting> {
    let found = SETTINGS.iter().find(|(id, _)| *id == field);
    found.map(|(_, setting)| *setting)
}

fn setting_help(setting: Setting, on: Option<bool>) -> &'static str {
    match setting {
        _ if on.is_none() => "Not known",
        Setting::Calls if on == Some(true) => "While a program listens. Off: always music",
        Setting::Calls => "Off: their microphones stay silent",
        Setting::Pause => "Music players wait for you",
        Setting::MuteBluetooth | Setting::MuteUnplugged => "So nothing sounds from the computer",
    }
}

/// A key that goes along a column.
fn walk_key(key: Key) -> Option<Walk> {
    Some(match key {
        Key::Up => Walk::Up,
        Key::Down => Walk::Down,
        Key::Home => Walk::First,
        Key::End => Walk::Last,
        _ => return None,
    })
}

/// A key for a level.
fn level_key(key: Key, fine: bool) -> Option<LevelKey> {
    Some(match key {
        Key::Up | Key::Right => LevelKey::Step { up: true, fine },
        Key::Down | Key::Left => LevelKey::Step { up: false, fine },
        Key::Home => LevelKey::Least,
        Key::End => LevelKey::Most,
        Key::Backspace => LevelKey::Back,
        Key::Char(letter) => LevelKey::Digit(char::from_u32(letter)?.to_digit(10)?),
        _ => return None,
    })
}

impl Host for Audio {
    fn draw(&mut self, state: StateId) -> View {
        match (state == PREFS, self.state == PREFS) {
            (true, false) => self.behind = self.open,
            (false, _) => self.behind = None,
            _ => {}
        }
        if self.state != state {
            // The hand does not go on where it cannot see what it holds. A level or a mark
            // may wait there, but nothing is pulled when the page comes back.
            (self.press, self.pull) = (None, None);
            self.model.ends_hold();
        }
        self.state = state;
        // What is open in the new drawing is told again.
        self.open = None;
        if self.chosen != self.model.chosen {
            self.begin_window();
        }
        self.chosen = self.model.chosen;
        self.rows = Self::shown(&self.make_rows());
        let view = self.see(state);
        self.drawn = fields_of(&view);
        view
    }

    fn hear(&mut self, engine: &Engine, effect: &Effect) -> Vec<Act> {
        // A press may have moved the marker.
        Looks::seen(self, engine);
        self.query = string(engine.search().0).trim().into();
        match effect {
            Effect::Row(RowId(id)) => {
                self.taken = None;
                let turn = self.model.choose(self.now(), ThingId(*id));
                self.sends(turn);
            }
            // The settings were left another way than back: what waited behind them is
            // over.
            Effect::IsShown { now, .. }
                if *now != PREFS
                    && engine.edit().is_none()
                    && (self.model.hand.is_some() || self.marked().is_some()) =>
            {
                self.open = None;
                let turn = self.empties();
                let mut acts = vec![Act::Forget];
                acts.extend(self.later(LEVEL, turn));
                return acts;
            }
            Effect::Command { id, .. } => return self.run(*id, engine),
            Effect::LookAgain => return self.wish(Wish::Read),
            // If the pointer still holds something, it was a key that has saved.
            Effect::Save(id, value) => {
                return self.saved(*id, value, engine.gesture().is_some());
            }
            Effect::Editing(id) => return self.opened(*id),
            Effect::Discarded(id @ (LEVEL | PLAYS | ROUTE)) => {
                self.open = None;
                let turn = self.empties();
                if engine.selected() != self.model.chosen.map(|it| RowId(it.0)) {
                    // Another row was pressed: its own drawing comes next.
                    self.sends(turn);
                    return Vec::new();
                }
                return self.later(*id, turn);
            }
            Effect::Changed(LEVEL | PLAYS | ROUTE, _) if self.late => {
                self.late = false;
                return self.redrawn();
            }
            Effect::DraftLost(LEVEL | PLAYS | ROUTE) => {
                let turn = self.empties();
                self.sends(turn);
            }
            Effect::OwnKey { field, key, shift } => return self.key(*field, *key, *shift),
            Effect::Dragged { field, grip, first } => return self.dragged(*field, *grip, *first),
            Effect::Refused(id) => {
                let view = engine.view();
                let why = view.command_place(*id).and_then(|at| view.commands[at].why);
                if let Some(why) = why {
                    let why = self.words.text(why);
                    self.note(&why, Tone::Why);
                }
            }
            _ => {}
        }
        Vec::new()
    }
}

impl Audio {
    /// Notes the time.
    pub(crate) fn at(&mut self, now: u64) {
        self.ms = self.ms.max(now);
    }

    /// When something is due, in the model or in the source.
    pub(crate) fn due(&self) -> Option<u64> {
        let all = [self.model.due(), self.source.due()];
        all.into_iter().flatten().min()
    }

    /// Time has passed.
    pub(crate) fn passes(&mut self, now: u64) -> Vec<Act> {
        self.at(now);
        let news = self.source.pass(self.ms);
        let now = self.now();
        let mut turns: Vec<_> = news.iter().map(|it| self.model.hear(now, it)).collect();
        turns.push(self.model.pass(now));
        self.after(turns)
    }

    /// Is the tab of the messages open?
    pub(crate) fn shows_messages(tab: Option<TabId>) -> bool {
        tab == Some(MESSAGES)
    }
}
