//! The panel's part of the engine: what it hands over to be shown, and what it does
//! with what the engine tells. Everything it knows is in [`Model`]; how it looks is in
//! [`crate::face`].
//!
//! There is one way from a change to the screen. Whatever happens, by a key or by the
//! daemon, goes to the model, which gives back a [`Turn`]. [`Battery::after`] sends what
//! is asked, and answers the engine with the acts that bring its drawing up to date.

use std::cell::Cell;

use battery_core::charge::Guard;
use battery_core::draft::{Draft, Key as Move};
use battery_core::idle::Hand;
use battery_core::levels::{Line, WARN_HIGH, WARN_LOW};
use battery_core::model::{Kind, Model, Page as Sheet, Row as Which};
use battery_core::news::Turn;
use battery_core::past::Range;
use battery_core::seam::{
    Can, Does as Then, Idle, Levels, Lid, News, Now, PackId, Period, Reserve, Rest, Tune, Want,
};
use battery_core::show::{Bottom, Why, Wish};
use battery_core::used::Sums;
use battery_core::wish::tune_of;
use frame::Meant;
use frame::parts::*;
use frame::text::{folded, folded_letters};
use frame::words::{Instead, Words};
use kit::because;
use kit::lane;
use kit::reason::Reason;
use kit::seam::Grip as Over;
use kit::tokens::DARK;
use kit::vessel;
use kit_core::core::engine::{Engine, Focus};
use kit_core::core::field::{Control, Field, Layout, Value, Zone};
use kit_core::core::find::Row;
use kit_core::core::ids::{CommandId, FieldId, Label, OptionId, StateId, TabId};
use kit_core::core::input::{Act, Effect, Grip, Key};
use kit_core::core::say::{Say as Said, Tone};
use kit_core::core::view::{
    Bar, Chord, Goto, Homes, Look, Panel, Place, Question, Role, SearchBox, Shape, StateFacts, View,
};
use kit_core::desk::Host;
use kit_core::desk::words::{Texts, letters, string};

use crate::board::HIGH;
use crate::ids::*;
use crate::levels::{Taken, lines_of, taken};
use crate::said::{LIDS, MODES, Voice};
use crate::source::Source;
use crate::{energy, history, sleep};

/// So many messages are kept.
const KEPT: usize = 100;

/// Something the panel has said.
pub struct Note {
    /// The minute of the day where the owner is.
    pub minute: u32,
    pub tone: Tone,
    pub text: String,
}

/// What is seen of the panel, as far as its sentences depend on it.
#[derive(Clone, Copy, PartialEq, Default)]
pub struct Seen {
    /// Only the list.
    pub narrow: bool,
    /// A field is open.
    pub editing: bool,
    /// The first word that is looked for.
    pub looks: bool,
    /// The field with the marker, open or not.
    pub marked: Option<FieldId>,
}

/// The hand on a picture.
#[derive(Clone, Copy, PartialEq)]
enum Held {
    /// It took hold where there is nothing to hold.
    Dead,
    /// A point of the history, or a row of the energy.
    Reads,
    /// A line of the battery, so far below its middle.
    Line(f32),
    /// A handle of the idle times, so far from its middle.
    Handle(f32),
}

/// What the pointer is over.
#[derive(Clone, Copy, PartialEq)]
pub enum Pointed {
    /// This place of the history.
    Moment(usize),
    /// This row of the energy.
    App(usize),
}

/// The value of a picture that was let go, until it is drawn again.
const LET_GO: [u32; 1] = [0];

#[derive(Clone, PartialEq)]
struct DrawnField {
    id: FieldId,
    off: bool,
    /// Its name and its help.
    words: Vec<String>,
    /// Why it does not apply now.
    why: Option<String>,
    /// The options of a choice, with why each one sleeps, if it does.
    offers: Vec<(String, Option<String>)>,
}

/// What only a new drawing can change: `Act::Follow` leaves tabs as they are, and the
/// field with the marker too, and cannot add a field.
#[derive(Clone, PartialEq, Default)]
struct Drawn {
    fields: Vec<DrawnField>,
    /// With what each is called, why it sleeps, and its mark.
    tabs: Vec<(TabId, Label, Option<String>, bool)>,
    /// The words of an open question and of its buttons.
    asks: String,
}

impl Drawn {
    fn of(view: &View, words: &Words) -> Self {
        // The same label can have another reason later, so its words are kept.
        let why = |it: Option<Label>| it.map(|it| words.text(it));
        let tabs = view.tabs.iter();
        let fields = view.fields.iter().map(|it| DrawnField {
            id: it.id,
            off: it.off,
            words: [Some(it.name), it.help]
                .into_iter()
                .flatten()
                .map(|it| words.text(it))
                .collect(),
            why: why(it.why),
            offers: match &it.control {
                Control::Pick { options, .. } => options
                    .iter()
                    .map(|it| (words.text(it.name), why(it.why)))
                    .collect(),
                _ => Vec::new(),
            },
        });
        Self {
            fields: fields.collect(),
            tabs: tabs
                .map(|it| (it.id, it.name, why(it.asleep), it.tells))
                .collect(),
            asks: Self::question(view, words),
        }
    }

    fn question(view: &View, words: &Words) -> String {
        let Some(question) = &view.question else {
            return String::new();
        };
        let buttons = view.commands.iter();
        let buttons = buttons.filter(|it| it.place == Place::Question);
        let labels = [question.says].into_iter().chain(buttons.map(|it| it.name));
        labels
            .map(|it| words.text(it))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn field(&self, id: FieldId) -> Option<&DrawnField> {
        self.fields.iter().find(|it| it.id == id)
    }

    /// Does this field offer the same in both? Its words and its reasons may be others.
    fn is_same(&self, other: &Self, id: FieldId) -> bool {
        let of = |all: &Self| {
            let field = all.field(id)?;
            let offers = field.offers.iter();
            let offers = offers.map(|(name, why)| (name.clone(), why.is_some()));
            Some((field.off, offers.collect::<Vec<_>>()))
        };
        of(self) == of(other)
    }

    /// Is there anything else in the other one, or was the marked field changed?
    fn is_other(&self, other: &Self, marked: Option<FieldId>) -> bool {
        let ids = |all: &Self| all.fields.iter().map(|it| it.id).collect::<Vec<_>>();
        let of = |all: &Self| marked.and_then(|id| all.field(id).cloned());
        self.tabs != other.tabs
            || self.asks != other.asks
            || ids(self) != ids(other)
            || of(self) != of(other)
    }
}

/// The Battery panel.
pub struct Battery {
    pub(crate) model: Model,
    pub(crate) words: Words,
    pub(crate) notes: Vec<Note>,
    pub(crate) seen: Cell<Seen>,
    /// How high a page is on this screen.
    pub(crate) high: Cell<f32>,
    /// The state that was drawn last.
    pub(crate) state: StateId,
    /// The field that is being edited.
    pub(crate) open: Option<FieldId>,
    /// The hand has changed what is in the open picture, even if it is the old value again.
    moved: bool,
    /// What it shows is not what holds: the hand has changed it.
    touched: bool,
    /// A field that shows what held when it was opened. It gets what holds now.
    stale: Option<FieldId>,
    /// The line may still say that nothing was done or saved.
    says_nothing: bool,
    pub(crate) pointed: Option<Pointed>,
    /// What the history and the energy open with.
    pub(crate) first: (Range, Period),
    source: Box<dyn Source>,
    /// The rows as the engine has them, and the words they are found by.
    rows: (Vec<(u32, u32)>, String),
    chosen: Option<Which>,
    /// What only a new drawing can change, as the engine has it.
    drawn: Drawn,
    /// The tab that is open on each row, as the engine remembers it.
    tabs: [Sheet; ROWS.len()],
    /// What the question is about.
    asked: Option<StateId>,
    held: Option<Held>,
    /// The word that is looked for.
    looks_for: String,
    ms: u64,
    /// Labels for sentences that are made when they are drawn: at rest, about what is in the
    /// hand, why that cannot be, and about a picture that is only read.
    rest: Label,
    help: Label,
    wrong: Label,
    reads: Label,
}

impl Texts for Battery {
    fn text(&self, label: Label) -> String {
        if label == self.rest {
            self.at_rest()
        } else if label == self.help {
            let away = self.is_let_go();
            let away = away.then(|| self.words.say("Let go here: nothing changes"));
            away.or_else(|| self.voice().draft()).unwrap_or_default()
        } else if label == self.wrong {
            let rule = self.model.rule();
            rule.map_or_else(String::new, |it| self.voice().rule(it))
        } else if label == self.reads {
            // The engine keeps this label on a picture that is opened.
            let hand = match self.model.draft {
                Some(Draft::Moment(_) | Draft::App(_)) => self.voice().draft(),
                _ => self.pointed_at(),
            };
            hand.unwrap_or_else(|| match self.model.page {
                Sheet::Used => self.words.say("↑ ↓ reads it row by row"),
                _ => self.voice().history(),
            })
        } else {
            self.words.text(label)
        }
    }
    fn title(&self) -> String {
        self.words.say("Battery")
    }
}

/// The tab of the engine for a page of the record, and back.
const SHEETS: [(TabId, Sheet); 4] = [
    (FIRST, Sheet::First),
    (LEVELS, Sheet::Levels),
    (USED, Sheet::Used),
    (HEALTH, Sheet::Health),
];

pub fn tab_of(sheet: Sheet) -> TabId {
    let found = SHEETS.iter().find(|it| it.1 == sheet);
    found.map_or(FIRST, |it| it.0)
}

fn sheet_of(tab: TabId) -> Option<Sheet> {
    SHEETS.iter().find(|it| it.0 == tab).map(|it| it.1)
}

/// The four switches of the hardware with their fields.
const TUNES: [(FieldId, Tune, &str); 4] = [
    (ADAPTIVE, Tune::Adaptive, "Hardware follows the power mode"),
    (TRICKLE, Tune::Trickle, "Charges gently · not a limit"),
    (SCREEN, Tune::Screen, "May change the colours"),
    (
        GRAPHICS,
        Tune::Graphics,
        "The graphics chip follows the load",
    ),
];

pub const RANGES: [(Range, &str); 3] = [
    (Range::Hours, "6h"),
    (Range::Day, "24h"),
    (Range::Week, "7d"),
];
pub const PERIODS: [(Period, &str); 2] =
    [(Period::Charge, "Since charge"), (Period::Week, "7 days")];

/// What a level can do, by the number of its option.
pub fn does_at(option: u32) -> Then {
    match MODES.get((option as usize).wrapping_sub(1)) {
        Some((mode, _)) => Then::Use(*mode),
        None => Then::Keep,
    }
}

fn option_of(does: Then) -> u32 {
    let mode = |mode| MODES.iter().position(|it| it.0 == mode).unwrap_or(0);
    match does {
        Then::Keep => 0,
        Then::Use(it) => mode(it) as u32 + 1,
    }
}

fn place_of<T: PartialEq, U>(all: &[(T, U)], wanted: &T) -> u32 {
    all.iter().position(|it| it.0 == *wanted).unwrap_or(0) as u32
}

/// Is this field a picture of the panel's own?
pub fn is_own(id: FieldId) -> bool {
    let own = [
        MOMENT, APPS, LIMITS, LOW, CRITICAL, RESERVE_AT, ON_BATTERY, PLUGGED,
    ];
    own.contains(&id)
}

impl Battery {
    /// The panel, which has heard nothing yet. `instead` has other words for its own.
    pub fn new(source: Box<dyn Source>, instead: Instead) -> Self {
        let mut words = Words::new(instead);
        let rest = words.keep("the sentence at rest".into());
        let help = words.keep("the help of what is in the hand".into());
        let wrong = words.keep("why what is in the hand cannot be".into());
        let reads = words.keep("the help of a picture".into());
        words.forget();
        let first = (Range::Hours, Period::Week);
        Self {
            model: Model::new(first.0, first.1),
            words,
            notes: Vec::new(),
            seen: Cell::default(),
            high: Cell::new(HIGH),
            state: NEW,
            open: None,
            moved: false,
            touched: false,
            stale: None,
            says_nothing: false,
            pointed: None,
            first,
            source,
            rows: Default::default(),
            chosen: None,
            drawn: Drawn::default(),
            tabs: [Sheet::First; ROWS.len()],
            asked: None,
            held: None,
            looks_for: String::new(),
            ms: 0,
            rest,
            help,
            wrong,
            reads,
        }
    }

    /// Notes what is seen of the panel.
    pub(crate) fn look_at(&self, engine: &Engine) {
        let marked = engine.field_id();
        self.seen.set(Seen {
            narrow: !engine.page_seen(),
            editing: engine.edit().is_some(),
            looks: !engine.search().0.is_empty(),
            marked: marked.filter(|_| engine.focus() == Focus::Field),
        });
    }

    /// The panel's fixed facts.
    pub fn facts() -> Panel {
        let states = [MAIN, NEW, DOWN, NOTHING, PREFS, CALIBRATE, RESERVE];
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
            // Everything stays usable while it is read again.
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
            high: self.high.get(),
        }
    }

    /// Now, by both clocks.
    pub(crate) fn now(&self) -> Now {
        Now {
            ms: self.ms,
            utc: self.source.utc(self.ms),
            offset: self.source.offset(self.ms),
        }
    }

    /// The state that shows the record as it is.
    pub(crate) fn home(&self) -> StateId {
        use battery_core::model::Service;
        match self.model.service {
            Service::New => NEW,
            Service::Down => DOWN,
            Service::Well => MAIN,
        }
    }

    /// Is there anything whose first view can be set? A computer that has no battery has
    /// neither a history nor an energy by app.
    pub(crate) fn has_first(&self) -> bool {
        self.model.battery.is_some() || self.home() != MAIN
    }

    /// The row that a page is about, if there is one.
    pub(crate) fn here(&self, state: StateId) -> Option<Which> {
        (state != NOTHING && self.home() == MAIN).then_some(self.model.row)
    }

    /// Does the hand hold a line, but so far away that it lets it go?
    fn is_let_go(&self) -> bool {
        matches!(self.held, Some(Held::Line(_) | Held::Handle(_))) && !self.model.is_changed()
    }

    /// The sentence while there is nothing else to say.
    fn at_rest(&self) -> String {
        let voice = self.voice();
        let bottom = self.model.bottom();
        voice.bottom(bottom, || {
            if self.model.is_busy(Kind::Read) {
                return voice.say("Reading again");
            }
            if self.state == PREFS {
                return voice.say("Settings and messages");
            }
            if self.state == NOTHING {
                return voice.say("Nothing found");
            }
            if let Some(says) = self.pointed_at() {
                return says;
            }
            let (row, page) = (self.model.row, self.model.page);
            let found = voice.found(row, &self.looks_for);
            found.unwrap_or_else(|| voice.at_rest(row, page))
        })
    }

    /// What there is to say of the row of the energy under the pointer.
    fn pointed_at(&self) -> Option<String> {
        let voice = self.voice();
        match (self.pointed?, self.model.sums()) {
            (Pointed::App(at), Sums::Known(sum)) => {
                Some(voice.usage(sum.lines.get(at)?, sum.total))
            }
            (Pointed::Moment(at), _) => Some(voice.spot(&self.model.spot(at)?)),
            _ => None,
        }
    }

    // ---- What the engine is told ----

    fn row_look_up(&self, row: Which) -> Row {
        let voice = self.voice();
        let name = voice.row(row);
        let words = [voice.row_words(row), voice.row_words_now(row)].join(" ");
        Row {
            id: row_id(row),
            name: folded_letters(&name),
            text: folded_letters(&name),
            words: words.split_whitespace().map(folded_letters).collect(),
            kinds: Vec::new(),
            away: false,
            helper: false,
            allowed: true,
            leads_to: Some(MAIN),
            enter: None,
            heading: match row {
                Which::Battery => 0,
                Which::Mode(_) => 1,
                Which::Rest(_) => 2,
            },
            place: 0,
            hidden: false,
        }
    }

    /// The rows there are.
    fn make_rows(&self) -> Vec<Row> {
        if self.home() != MAIN {
            return Vec::new();
        }
        let rows = self.model.rows().into_iter();
        rows.map(|it| self.row_look_up(it)).collect()
    }

    /// What there is to compare of them.
    fn shown(rows: &[Row]) -> (Vec<(u32, u32)>, String) {
        let ids = rows.iter().map(|row| (row.id.0, row.heading)).collect();
        let words = rows.iter().flat_map(|row| &row.words);
        let words: Vec<_> = words.map(|it| string(it)).collect();
        (ids, words.join(" "))
    }

    /// Why the core says no, for a label.
    fn why(&mut self, wish: Wish) -> Option<Label> {
        let why = self.model.why(wish)?;
        let why = self.voice().why(why);
        Some(self.words.keep_reason(why))
    }

    /// The same, but not because something else is being saved: that passes, and a
    /// button that dims for half a second only flickers. A press says why. The battery
    /// itself takes longer.
    fn why_for_long(&mut self, wish: Wish) -> Option<Label> {
        match self.model.why(wish) {
            Some(Why::Saving | Why::Reading | Why::Away) => None,
            _ => self.why(wish),
        }
    }

    /// What the large button does on this row.
    pub(crate) fn act_of(row: Which) -> Wish {
        match row {
            Which::Battery => Wish::Protect,
            Which::Mode(mode) => Wish::Mode(mode),
            Which::Rest(rest) => Wish::Rest(rest),
        }
    }

    /// What would be drawn now, without telling the engine.
    #[cfg(test)]
    pub(crate) fn fresh(&mut self, state: StateId) -> View {
        self.see(state)
    }

    fn see(&mut self, state: StateId) -> View {
        let home = self.home();
        let settings = state == PREFS;
        let asks = state == CALIBRATE || state == RESERVE;
        let bare = state == NOTHING || home != MAIN;
        let rows = if state == NOTHING {
            Vec::new()
        } else {
            self.make_rows()
        };
        let mut view = View {
            // The panel opens as a list; the page is one key away.
            shape: if settings || asks {
                Shape::Open
            } else {
                Shape::Narrow
            },
            has_page: true,
            search: Some(SearchBox {
                asleep: false,
                why: None,
                text: Vec::new(),
            }),
            rows,
            selected: (home == MAIN).then(|| row_id(self.model.row)),
            no_selection: bare,
            fields: Vec::new(),
            commands: Vec::new(),
            tabs: Vec::new(),
            open_tab: None,
            question: None,
            countdown: None,
            bar: self.bar(state),
            // Each row keeps its own tab.
            context: None,
            homes: self.homes(),
            start_on: None,
        };
        self.everywhere(&mut view);
        if settings {
            self.settings(&mut view);
        } else {
            self.page(bare, state == NOTHING, &mut view);
        }
        if asks {
            self.ask(state, &mut view);
        }
        view
    }

    fn homes(&self) -> Homes {
        Homes {
            after_settings: Some(self.home()),
            after_nothing: Some(self.home()),
        }
    }

    /// The colour of the sentence at rest.
    fn worry(&self, state: StateId) -> Tone {
        let model = &self.model;
        let warns = match model.row {
            _ if state == PREFS || state == NOTHING => false,
            Which::Battery => model.is_worrying(),
            Which::Mode(_) | Which::Rest(Rest::Lock) => false,
            Which::Rest(rest) => !model.dozes() || model.blocks(rest).is_some(),
        };
        if warns { Tone::Warn } else { Tone::Plain }
    }

    fn bar(&self, state: StateId) -> Bar {
        let reads = self.model.is_busy(Kind::Read);
        let bottom = self.model.bottom();
        let (tone, holds) = match bottom {
            Bottom::Down => (Tone::Err, true),
            Bottom::New => (Tone::Busy, false),
            Bottom::Counts(_) => (Tone::Warn, true),
            Bottom::Password
            | Bottom::Resting(_)
            | Bottom::Setting(_)
            | Bottom::Switching(_)
            | Bottom::Saving(_) => (Tone::Busy, true),
            Bottom::Unknown(_) => (Tone::Warn, true),
            Bottom::Refused(_) | Bottom::Stuck(_) => (Tone::Err, true),
            Bottom::Calibrating(_) => (Tone::Plain, false),
            Bottom::Old(_) => (Tone::Warn, false),
            Bottom::Rest if reads => (Tone::Busy, false),
            Bottom::Rest => (self.worry(state), false),
        };
        Bar {
            says: self.rest,
            at_rest: true,
            tone,
            holds,
            runs: tone == Tone::Busy,
            // The panel counts by itself, in the sentence and in the line under it.
            told: matches!(bottom, Bottom::Counts(_)),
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
        let awake = self.why_for_long(Wish::Awake);
        let on = self.model.sleep.as_ref().is_some_and(|it| it.awake);
        let keep = if on {
            "Let it sleep again"
        } else {
            "Keep awake"
        };
        let stop = self.why(Wish::Stop);
        let again = self.why(Wish::Again);
        let leave = self.why(Wish::Drop);
        let protect = self.why_for_long(Wish::Protect);
        let rests = [Rest::Lock, Rest::Suspend, Rest::Hibernate];
        let rests = rests.map(|rest| self.why_for_long(Wish::Rest(rest)));
        let protects = self.voice().protects();
        let page = Place::Page;
        let w = &mut self.words;
        view.commands.extend([
            command(w, LOOK, Chord::F(5), Place::Top, "Read again").role(Role::Look),
            command(w, AWAKE, alt('w'), Place::Top, keep).asleep(awake),
            command(w, GEAR, Chord::AltEnter, Place::Top, "Battery settings").role(Role::Settings),
        ]);
        let mut hidden = vec![
            command(w, AWAKE_TOO, alt('k'), page, keep).asleep(awake),
            named(PROTECT, alt('b'), page, w.keep(protects)).asleep(protect),
            command(w, LOCK, alt('l'), page, "Lock now").asleep(rests[0]),
            command(w, SUSPEND, alt('u'), page, "Suspend now").asleep(rests[1]),
            command(w, HIBERNATE, alt('h'), page, "Hibernate now").asleep(rests[2]),
            command(w, STOP, alt('x'), page, "Stop").asleep(stop),
            command(w, AGAIN, alt('r'), page, "Try again").asleep(again),
            command(w, LEAVE, alt('z'), page, "Leave it").asleep(leave),
        ];
        for command in &mut hidden {
            command.direct = true;
        }
        view.commands.extend(hidden);
        self.hints(view);
    }

    /// Is a command that only stands in the line at the bottom seen there now?
    pub(crate) fn is_hinted(&self, id: CommandId) -> bool {
        match self.model.bottom() {
            Bottom::Counts(_) | Bottom::Calibrating(_) => id == STOP_HINT,
            Bottom::Unknown(_) | Bottom::Refused(_) | Bottom::Stuck(_) => {
                id == AGAIN_HINT || id == LEAVE_HINT
            }
            _ => false,
        }
    }

    /// The commands of the line at the bottom. They are always there, for the engine takes
    /// none that comes later. One that is not seen has no key: that is the page's then.
    fn hints(&mut self, view: &mut View) {
        let calibrates = matches!(self.model.bottom(), Bottom::Calibrating(_));
        let stop = if calibrates { "stop" } else { "cancel" };
        for (id, key, name) in [
            (STOP_HINT, 'c', stop),
            (AGAIN_HINT, 'r', "retry"),
            (LEAVE_HINT, 'z', "drop"),
        ] {
            let key = if self.is_hinted(id) {
                alt(key)
            } else {
                Chord::None
            };
            let w = &mut self.words;
            view.commands.push(command(w, id, key, Place::Bar, name));
        }
    }

    /// The page, or what stands in its place.
    fn page(&mut self, bare: bool, nothing: bool, view: &mut View) {
        let down = self.home() == DOWN;
        let page = Place::Page;
        let none = match (self.home(), nothing) {
            (DOWN, _) => Some(because!("The power service does not answer")),
            (NEW, _) => Some(because!("Nothing is known yet")),
            (_, true) => Some(because!("Nothing found")),
            _ => None,
        };
        let none = none.map(|because| self.words.why(because));
        if nothing && !down {
            let w = &mut self.words;
            let mut clear = command(w, CLEAR, Chord::None, page, "Clear the search")
                .role(Role::ClearSearch)
                .main();
            clear.on_esc = true;
            view.commands.push(clear);
        } else if self.home() != MAIN {
            let label = self.words.label("Ask the service again");
            view.commands
                .push(named(GO, Chord::None, page, label).main());
        } else {
            let row = self.model.row;
            let why = self.why_for_long(Self::act_of(row));
            let label = self.voice().does_go(row);
            let label = self.words.keep(label);
            let go = named(GO, Chord::None, page, label).main();
            view.commands.push(go.asleep(why));
        }
        self.seats(none, view);
        self.tabs(none, view);
        if !bare {
            view.fields = self.fields();
        }
    }

    /// The five buttons beside the large one, and the key of a mode.
    fn seats(&mut self, none: Option<Label>, view: &mut View) {
        let page = Place::Page;
        let mode = match (self.here(MAIN), self.model.row) {
            (Some(_), Which::Mode(mode)) => Some(mode),
            _ => None,
        };
        let use_why = none.or_else(|| match mode {
            Some(mode) => self.why_for_long(Wish::Mode(mode)),
            None => Some(self.words.why(because!("Choose a power mode first"))),
        });
        let once = none.or_else(|| self.why_for_long(Wish::Once));
        let pause = none.or_else(|| self.why_for_long(Wish::Pause));
        let stops = self.stops();
        let measure = none.or_else(|| match stops {
            // Whatever is found or not: a countdown can always be cancelled.
            true => None,
            false => self.why_for_long(Wish::Calibrate),
        });
        let measure = measure.filter(|_| !stops);
        let follow = none.or_else(|| self.why_for_long(Wish::Follow));
        let types = none.or_else(|| {
            let why = self.number_here().err()?;
            Some(self.words.keep_reason(why))
        });
        let voice = self.voice();
        let paused = self.model.this().is_some_and(|it| it.paused);
        let names = [
            voice.about_pack("Charge to 100% once", "Charge {} to 100% once"),
            if paused {
                voice.about_pack("Charge again", "Charge {} again")
            } else {
                voice.about_pack("Pause charging", "Pause charging {}")
            },
            if self.model.counts().is_some() {
                voice.say("Cancel hibernating")
            } else if stops {
                voice.say("Stop calibrating")
            } else {
                voice.about_pack("Calibrate", "Calibrate {}")
            },
        ];
        let [once_name, pause_name, measure_name] = names.map(|it| self.words.keep(it));
        let w = &mut self.words;
        let mut use_it = command(w, USE, alt('m'), page, "Use this mode").asleep(use_why);
        use_it.direct = true;
        let mut measure = named(MEASURE, alt('c'), page, measure_name).asleep(measure);
        if stops {
            // The countdown can be cancelled from the list too.
            measure.direct = true;
        } else {
            measure = measure.to(Goto::State(CALIBRATE));
        }
        view.commands.extend([
            use_it,
            named(ONCE, alt('o'), page, once_name).asleep(once),
            named(PAUSE, alt('p'), page, pause_name).asleep(pause),
            measure,
            command(w, FOLLOW, alt('a'), page, "Let the levels switch the mode").asleep(follow),
            command(w, TYPE, alt('v'), page, "Type an exact number").asleep(types),
        ]);
    }

    /// Does Alt C stop something, and not begin it?
    pub(crate) fn stops(&self) -> bool {
        self.model.counts().is_some() || self.model.is_calibrating()
    }

    fn tabs(&mut self, none: Option<Label>, view: &mut View) {
        let model = &self.model;
        let first = match model.row {
            Which::Battery => "History",
            Which::Mode(_) => "Power mode",
            Which::Rest(_) => "Sleep",
        };
        let mark = [Kind::Battery, Kind::Levels, Kind::Reserve];
        let mark = mark.into_iter().any(|kind| model.failed(kind).is_some());
        let bare = model.battery.is_none();
        let on = model.row == Which::Battery;
        let page = model.page;
        let w = &mut self.words;
        let no = none.or_else(|| bare.then(|| w.why(because!("No battery here"))));
        let only = no.or_else(|| (!on).then(|| w.why(because!("On the row Battery"))));
        view.tabs = vec![
            tab(w, FIRST, Chord::None, first, none),
            tab(w, LEVELS, Chord::F(7), "Levels", no),
            tab(w, USED, Chord::F(8), "Energy by app", only),
            tab(w, HEALTH, Chord::F(9), "Health", only),
        ];
        view.tabs[1].tells = mark;
        view.open_tab = Some(tab_of(page));
    }

    // ---- The fields ----

    /// The fields of all tabs of the row. Those of the others are not seen, but the
    /// marker goes to them when their tab is opened.
    fn fields(&mut self) -> Vec<Field> {
        let mut all = Vec::new();
        if self.model.battery.is_some() {
            self.level_fields(&mut all);
        }
        match self.model.row {
            Which::Battery => self.battery_fields(&mut all),
            Which::Mode(_) => self.mode_fields(&mut all),
            Which::Rest(_) => self.sleep_fields(&mut all),
        }
        // The daemon decides all of them. The engine would keep what was asked for, and
        // say by itself that it is saved.
        for field in &mut all {
            field.acts = true;
            // Tab keeps what is in the hand. In these two nothing is, they are only read.
            field.tab_keeps = ![MOMENT, APPS].contains(&field.id);
        }
        all
    }

    /// A picture that is a field. `said` stands in the line while it is marked.
    fn own(&mut self, id: FieldId, name: &str, on: TabId, said: String, turns: bool) -> Field {
        let help = if self.open == Some(id) {
            self.help
        } else if id == MOMENT || id == APPS {
            // What the pointer is over matters more than how the keys go.
            self.reads
        } else {
            self.words.keep(said)
        };
        let control = Control::Own {
            value: letters(&self.value_of(id)),
            editing: 0,
            up_down: id != MOMENT,
            left_right: turns,
            said: None,
        };
        let mut it = field(&mut self.words, id, name, Zone::Tab(on), control);
        it.help = Some(help);
        // The engine keeps the field as it was when it was opened, and shows this only while
        // it is wrong.
        it.rule = Some(self.wrong);
        it.acts = true;
        it
    }

    /// The value a picture is drawn with, in words: what the daemon holds, and not what the
    /// hand has done with it. The engine would take that for news of the field, see "News for
    /// an open edit" in `ENGINE.md`. It is told of it as of what was typed, see `truth`.
    pub(crate) fn value_of(&self, id: FieldId) -> String {
        let voice = self.voice();
        let model = &self.model;
        let charge = |line| {
            model
                .level_at(line)
                .map_or("–".into(), |it| format!("{it}%"))
        };
        match id {
            LIMITS => model
                .limits()
                .map_or("–".into(), |it| Voice::range((it.resume, it.stop))),
            LOW => charge(Line::Low),
            CRITICAL => charge(Line::Critical),
            RESERVE_AT => charge(Line::Hibernate),
            ON_BATTERY | PLUGGED => match model.times() {
                Some(times) => voice.idle(&times, id == PLUGGED),
                None => "–".into(),
            },
            _ => String::new(),
        }
    }

    fn battery_fields(&mut self, all: &mut Vec<Field>) {
        let range = place_of(&RANGES, &self.model.range);
        let period = place_of(&PERIODS, &self.model.period);
        let mut moment = self.own(MOMENT, "Charge over time", FIRST, String::new(), true);
        moment.does = Some(self.words.label("now"));
        // Without a sum there is nothing to choose, and neither is drawn or there.
        let sure = match self.model.sums() {
            Sums::Known(sum) => Some(self.voice().sure(sum.sure)),
            _ => None,
        };
        let w = &mut self.words;
        let control = pick(w, &RANGES.map(|it| it.1), range, Layout::Line);
        let mut look = field(w, RANGE, "Range", Zone::Tab(FIRST), control)
            .help(w, "Counts only the time it was on");
        look.view_only = true;
        all.extend([look, moment]);
        let Some(sure) = sure else {
            return;
        };
        let control = pick(w, &PERIODS.map(|it| it.1), period, Layout::Line);
        let mut look = field(w, PERIOD, "Period", Zone::Tab(USED), control);
        look.help = Some(w.keep(sure));
        look.view_only = true;
        let mut apps = self.own(APPS, "Energy of each app", USED, String::new(), false);
        apps.does = Some(self.words.label("done"));
        all.extend([look, apps]);
    }

    fn mode_fields(&mut self, all: &mut Vec<Field>) {
        let tunes = self.model.modes.as_ref().map(|it| it.tunes);
        for (id, tune, help) in TUNES {
            let on = tunes.and_then(|it| tune_of(&it, tune));
            let name = self.voice().tune(tune);
            let why = match (tunes, on) {
                (None, _) => Some(because!("Power modes are not available")),
                (_, None) => Some(because!("This computer does not have it")),
                _ => None,
            };
            let w = &mut self.words;
            let why = why.map(|it| w.why(it));
            let mut it = field(w, id, "", Zone::Tab(FIRST), switch(on == Some(true)))
                .help(w, help)
                .off(why);
            it.name = w.keep(name);
            all.push(it);
        }
    }

    fn sleep_fields(&mut self, all: &mut Vec<Field>) {
        let times = self.model.times();
        let battery = self.model.battery.is_some();
        let no = !self.model.dozes();
        let no = no.then(|| self.words.why(because!("Automatic sleep is not available")));
        let twin = sleep::is_twin(&self.model);
        let said = |panel: &Self, plugged| match &times {
            Some(times) => panel.voice().idle(times, plugged),
            None => String::new(),
        };
        if battery {
            let help = said(self, false);
            let it = self.own(ON_BATTERY, "Idle, on battery", FIRST, help, true);
            all.push(it.off(no));
            let same = times.is_none_or(|it| it.same);
            let w = &mut self.words;
            let it = field(
                w,
                SAME,
                "Same when plugged in",
                Zone::Tab(FIRST),
                switch(same),
            );
            all.push(it.help(w, "One line for both").off(no));
        }
        let help = said(self, true);
        let why = no.or_else(|| twin.then(|| self.words.why(because!("Same as on battery"))));
        let it = self.own(PLUGGED, "Idle, plugged in", FIRST, help, true);
        all.push(it.off(why));
        let lid = times.map_or(0, |it| place_of(&LIDS, &it.lid));
        let sleep = self.model.sleep.as_ref();
        let can = |rest| sleep.is_none_or(|_| self.model.can(rest) != Can::No);
        let (suspend, hibernate) = (can(Rest::Suspend), can(Rest::Hibernate));
        let [no_suspend, no_hibernate] = [Rest::Suspend, Rest::Hibernate].map(|rest| {
            let why = self.voice().cannot(rest);
            self.words.keep_reason(why)
        });
        let w = &mut self.words;
        let mut control = pick(w, &LIDS.map(|it| it.1), lid, Layout::Line);
        if let Control::Pick {
            options, chosen, ..
        } = &mut control
        {
            if times.is_none() {
                *chosen = None;
            }
            for (option, (lid, _)) in options.iter_mut().zip(LIDS) {
                option.why = match lid {
                    Lid::Suspend | Lid::Both if !suspend => Some(no_suspend),
                    Lid::Hibernate | Lid::Both if !hibernate => Some(no_hibernate),
                    _ => None,
                };
                option.asleep = option.why.is_some();
            }
        }
        let it = field(w, LID, "Lid closed", Zone::Tab(FIRST), control);
        all.push(it.help(w, "What closing the lid does").off(no));
    }

    fn level_fields(&mut self, all: &mut Vec<Field>) {
        let Some(levels) = self.model.levels() else {
            return;
        };
        let on = Zone::Tab(LEVELS);
        let keys: Vec<String> = match &self.model.battery {
            Some(battery) => battery.packs.iter().map(|it| string(&it.key)).collect(),
            None => Vec::new(),
        };
        if self.model.has_several() {
            let battery = self.model.battery.as_ref();
            let at = battery.and_then(|it| it.packs.iter().position(|it| it.id == self.model.pack));
            let names: Vec<&str> = keys.iter().map(String::as_str).collect();
            let w = &mut self.words;
            let control = pick(w, &names, at.unwrap_or(0) as u32, Layout::Line);
            let mut it = field(w, PACK, "Limits of", on, control);
            it.view_only = true;
            all.push(it.help(w, "Limits belong to one battery"));
        }
        let goal = self.model.goal().to_string();
        let limits = self.model.limits().is_some();
        let calibrates = self.model.is_calibrating();
        let help = self.voice().limits_now();
        let it = self.own(LIMITS, "Limits", LEVELS, help, true);
        let why = match (limits, calibrates) {
            (false, _) => Some(because!("This battery has no limits")),
            (_, true) => Some(because!("Calibrating: Alt C stops it")),
            _ => None,
        };
        all.push(it.off(why.map(|why| self.words.why(why))));
        let w = &mut self.words;
        let mut tell =
            field(w, FULL, "", on, switch(levels.full)).help(w, "When the battery has reached it");
        tell.name = w.sentence("Tell me at {}%", &[&goal]);
        all.push(tell);
        let two = [
            (
                Line::Low,
                levels.low,
                [LOW, LOW_ON, LOW_DOES],
                ["Low level", "Low battery", "At the low level"],
            ),
            (
                Line::Critical,
                levels.critical,
                [CRITICAL, CRITICAL_ON, CRITICAL_DOES],
                [
                    "Critical level",
                    "Critical battery",
                    "At the critical level",
                ],
            ),
        ];
        let modes = self.model.modes.is_some();
        let no_modes = (!modes).then(|| self.words.why(because!("Power modes are not available")));
        for (line, level, [at, switched, does], [level_at, name, then]) in two {
            let voice = self.voice();
            let help = voice.starts(line, level.on);
            let tells = voice.does(line, level.does);
            all.push(self.own(at, level_at, LEVELS, help, false));
            let w = &mut self.words;
            let mut it = field(w, switched, name, on, switch(level.on));
            it.help = Some(w.keep(tells));
            all.push(it);
            let names = ["Tell only"].into_iter().chain(MODES.map(|it| it.1));
            let names: Vec<_> = names.collect();
            let mut control = pick(w, &names, option_of(level.does), Layout::Line);
            if let Control::Pick { options, .. } = &mut control {
                for option in options.iter_mut().skip(1) {
                    option.asleep = !modes;
                    option.why = no_modes;
                }
            }
            let off = match line {
                Line::Low => because!("Low battery is off"),
                _ => because!("Critical battery is off"),
            };
            let off = (!level.on).then(|| w.why(off));
            let it = field(w, does, then, on, control).help(w, "What happens then");
            all.push(it.off(off));
        }
        self.reserve_fields(self.model.reserve(), all);
    }

    /// What is not known is drawn, but nobody can use it.
    fn reserve_fields(&mut self, reserve: Option<Reserve>, all: &mut Vec<Field>) {
        let on = Zone::Tab(LEVELS);
        let cannot = match self.model.reserve_guard() {
            Guard::Cannot => Some(self.voice().cannot(Rest::Hibernate)),
            Guard::NotKnown => Some(self.voice().why(Why::NotKnown)),
            _ => None,
        };
        let cannot = cannot.map(|it| self.words.keep_reason(it));
        let help = self.voice().reserve(None);
        let it = self.own(RESERVE_AT, "Hibernating level", LEVELS, help, false);
        all.push(it.off(cannot));
        let w = &mut self.words;
        let is_on = reserve.is_some_and(|it| it.on);
        let mut it = field(w, RESERVE_ON, "Hibernate at a level", on, switch(is_on))
            .help(w, "Saves your work before it is empty")
            .off(cannot);
        if let Some(reserve) = reserve {
            it.name = w.sentence("Hibernate at {}%", &[&reserve.at.to_string()]);
        }
        it.acts = true;
        all.push(it);
        let off = (!is_on).then(|| w.why(because!("Hibernating at a level is off")));
        let (low, high) = (i64::from(WARN_LOW), i64::from(WARN_HIGH));
        // The engine takes a number without a value for a wrong one. No warning is 0 seconds
        // long, so that stands for one that nobody has told, and is written as "–".
        let warn = Control::Number {
            value: Some(reserve.map_or(0, |it| i64::from(it.warn))),
            min: if reserve.is_some() { low } else { 0 },
            max: high,
            step: 10,
        };
        let mut it = field(w, WARN, "Warns before", on, warn)
            .unit(w, " s")
            .help(w, "Time to cancel it · 30 to 300 s")
            .rule(w, "Takes 30 to 300 seconds");
        it.wording.zero = Some(w.label("–"));
        all.push(it.off(cannot.or(off)));
    }

    fn settings(&mut self, view: &mut View) {
        let (range, period) = self.first;
        let w = &mut self.words;
        view.tabs = vec![
            tab(w, GENERAL, Chord::None, "General", None),
            tab(w, MESSAGES, Chord::F(1), "Messages", None),
        ];
        view.open_tab = Some(GENERAL);
        if !self.has_first() {
            return;
        }
        let w = &mut self.words;
        let on = Zone::Tab(GENERAL);
        let range = place_of(&RANGES, &range);
        let control = pick(w, &RANGES.map(|it| it.1), range, Layout::Line);
        let one = field(w, FIRST_RANGE, "History opens with", on, control);
        let period = place_of(&PERIODS, &period);
        let control = pick(w, &PERIODS.map(|it| it.1), period, Layout::Line);
        let two = field(w, FIRST_PERIOD, "Energy opens with", on, control);
        view.fields = vec![
            one.help(w, "What the chart shows first"),
            two.help(w, "What the list adds up first"),
        ];
    }

    /// The two questions.
    fn ask(&mut self, state: StateId, view: &mut View) {
        let back = Goto::State(self.home());
        let voice = self.voice();
        let (says, yes) = if state == CALIBRATE {
            let yes = voice.about_pack("Calibrate", "Calibrate {}");
            (voice.say("Takes hours · keep it plugged in"), yes)
        } else {
            let reserve = self.model.reserve();
            let (at, warn) = reserve.map_or((0, 0), |it| (it.at, it.warn));
            let yes = voice.fill("Hibernate at {}%", &[&at.to_string()]);
            (voice.before_hibernating(at, warn), yes)
        };
        let says = self.words.keep(says);
        let yes = self.words.keep(yes);
        let w = &mut self.words;
        let place = Place::Question;
        view.commands.extend([
            command(w, NO, Chord::Esc, place, "Cancel").to(back),
            named(YES, Chord::Enter, place, yes).to(back).main(),
        ]);
        view.question = Some(Question {
            says,
            esc: back,
            firm: None,
        });
    }

    // ---- What happens ----

    /// Everything goes this way: sends what is asked, brings the engine's drawing up
    /// to the record, and says what there is to say.
    fn after(&mut self, turns: Vec<Turn>) -> Vec<Act> {
        let mut said = Vec::new();
        for turn in turns {
            said.extend(self.send(turn));
        }
        // With a battery that is back its tabs are too, and the engine opens the one that
        // was open.
        let page = self.tabs[row_place(self.model.row)];
        if page != self.model.page && self.model.has_page(page) {
            said.extend(self.turned(self.model.row, page));
        }
        let mut acts = self.redrawn();
        acts.append(&mut said);
        acts
    }

    /// Sends what is asked, and keeps what is said.
    fn send(&mut self, turn: Turn) -> Option<Act> {
        let says = self.voice().turn(&turn);
        for ask in turn.asks {
            self.source.ask(self.ms, ask);
        }
        let (text, tone, aloud) = says?;
        self.note(&text, tone);
        let label = self.words.keep(text);
        aloud.then_some(Act::Say(Said::Own(label), tone, None))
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
        let now = self.now();
        let local = battery_core::clock::local(now.utc, now.offset);
        self.notes.push(Note {
            minute: battery_core::clock::minute_of(local),
            tone,
            text: text.into(),
        });
    }

    fn say(&mut self, text: String, tone: Tone) -> Act {
        self.note(&text, tone);
        Act::Say(Said::Own(self.words.keep(text)), tone, None)
    }

    /// Is what the open question asks about still to be decided?
    fn is_asking(&self) -> bool {
        let model = &self.model;
        match self.state {
            CALIBRATE => {
                let why = model.why(Wish::Calibrate);
                !self.stops() && matches!(why, None | Some(Why::Busy))
            }
            RESERVE => {
                let on = model.reserve().is_none_or(|it| it.on);
                !on && !model.cannot_hibernate() && model.battery.is_some()
            }
            _ => false,
        }
    }

    /// What the engine must be told so that it shows the record as it is.
    ///
    /// Five times it ends early, with an act by which the engine draws the state again. The
    /// engine asks for the view then and comes back here, and all that is left out now is
    /// done in that round. They stand in this order because each takes for granted what the
    /// ones before it have seen to:
    ///
    /// 1. The state or the row is not the one to be in: the battery is gone, or a question
    ///    has no use any more. First, as everything below is about the state that stays.
    /// 2. A picture is in the hand, and what is held there is gone. Before the view is made,
    ///    which would draw it once more as held.
    /// 3. The field that is open sleeps now. This needs the view, and comes before 4: what
    ///    is asleep offers nothing that could be compared.
    /// 4. An open choice offers something else. It is shut first, and before 5, for a
    ///    drawing would open it again with what was chosen.
    /// 5. The page has other tabs or fields than were drawn, asks something else, or the field
    ///    with the marker looks different. Last, when nothing is open any more that a new
    ///    drawing could lose.
    ///
    /// Otherwise the engine takes the new view as it stands, without drawing the state again,
    /// so that the marker, a word that is typed and the hand stay where they are.
    pub(crate) fn redrawn(&mut self) -> Vec<Act> {
        let mut acts = Vec::new();
        let home = self.home();
        let stays = match self.state {
            PREFS => true,
            NOTHING => home == MAIN,
            CALIBRATE | RESERVE => home == MAIN && self.is_asking(),
            _ => false,
        };
        let row = (home == MAIN).then_some(self.model.row);
        if self.chosen != row
            && let Some(row) = row
        {
            acts.push(Act::Keep(row_id(row)));
        }
        if !stays && (self.state != home || self.chosen != row) {
            (self.open, self.held) = (None, None);
            // Not `Show`: that would take the marker out of the search.
            acts.push(Act::Go(Goto::State(home)));
            return acts;
        }
        if !matches!(self.pointed, Some(Pointed::Moment(at)) if at < self.model.places()) {
            let app = matches!(self.pointed, Some(Pointed::App(_)));
            self.pointed = self.pointed.filter(|_| app);
        }
        let rows = self.make_rows();
        let shown = Self::shown(&rows);
        let (changed, reworded) = (shown.0 != self.rows.0, shown.1 != self.rows.1);
        if (changed || reworded) && self.state != NOTHING {
            acts.push(Act::Rows(rows));
        }
        self.rows = shown;
        // What the hand holds may be gone.
        if let Some(id) = self.open.filter(|id| is_own(*id))
            && !self.holds(id)
        {
            self.open = None;
            self.held = None;
            acts.push(Act::Go(Goto::State(self.state)));
            return acts;
        }
        let view = self.see(self.state);
        let is_off = |id: FieldId| view.fields.iter().any(|it| it.id == id && it.off);
        if self.open.is_some_and(is_off) {
            // It cannot be set any more.
            (self.open, self.held) = (None, None);
            acts.push(Act::Go(Goto::State(self.state)));
            return acts;
        }
        let drawn = Drawn::of(&view, &self.words);
        // What an open choice offers has changed. It is shut, and the marker stays. The words
        // of a picture follow the hand.
        let open = self.open.filter(|id| !is_own(*id));
        if let Some(id) = open.filter(|id| !drawn.is_same(&self.drawn, *id)) {
            (self.open, self.held) = (None, None);
            // It is shut first: a drawing opens again what is open, with what was chosen.
            acts.push(Act::Edit(id, false));
            acts.push(Act::Go(Goto::State(self.state)));
            acts.push(Act::Edit(id, false));
            return acts;
        }
        let seen = self.seen.get();
        let marked = seen.marked.filter(|_| !seen.editing);
        if self.state != NOTHING && drawn.is_other(&self.drawn, marked) {
            acts.push(Act::Go(Goto::State(self.state)));
            // The marker would go back to the list.
            let stays = |id: &FieldId| view.fields.iter().any(|it| it.id == *id && !it.off);
            acts.extend(marked.filter(stays).map(|id| Act::Edit(id, false)));
            return acts;
        }
        // The field with the marker stays as it was drawn.
        let was = std::mem::replace(&mut self.drawn, drawn);
        for field in &mut self.drawn.fields {
            if let Some(old) = was
                .field(field.id)
                .filter(|_| seen.marked == Some(field.id))
            {
                field.clone_from(old);
            }
        }
        acts.push(Act::Homes(self.homes()));
        let truth = self.truth(&view.fields);
        acts.push(Act::Follow(Box::new(view), true));
        if self.state == NOTHING && (changed || reworded) {
            acts.push(Act::Again);
        }
        acts.extend(truth);
        acts
    }

    /// The values that the record decides. The engine leaves the marked field as the
    /// hand has set it, and does not know when that was refused.
    fn truth(&mut self, fields: &[Field]) -> Vec<Act> {
        let mut acts = Vec::new();
        self.moved |= self.open.is_some_and(is_own) && self.model.is_changed();
        for field in fields {
            let open = self.open == Some(field.id);
            if open && self.touched && !is_own(field.id) {
                continue;
            }
            let value = match self.voice().draft() {
                Some(draft) if open && self.model.is_changed() => Value::Own(letters(&draft)),
                _ => field.control.value(),
            };
            // To give an open picture a value is to say that somebody has typed it.
            if !open || !is_own(field.id) || self.moved {
                acts.push(Act::Put(field.id, value));
            }
            if is_own(field.id) {
                acts.push(Act::Invalid(field.id, open && self.model.rule().is_some()));
            }
        }
        acts
    }

    /// Does the engine show something else in this field than what holds?
    fn is_touched(&mut self, engine: &Engine, id: FieldId) -> bool {
        let value = |view: &View| Some(view.fields[view.any_field(id)?].control.value());
        let state = self.state;
        value(engine.view()) != value(&self.see(state))
    }

    /// Is something chosen in this field that is not offered, and that does not hold either?
    fn is_gone(&mut self, engine: &Engine, id: FieldId) -> bool {
        let chosen = |view: &View| match &view.fields[view.any_field(id)?].control {
            Control::Pick {
                chosen, options, ..
            } => options.iter().find(|it| Some(it.id) == *chosen).cloned(),
            _ => None,
        };
        let Some(shown) = chosen(engine.view()).filter(|it| it.asleep) else {
            return false;
        };
        let state = self.state;
        chosen(&self.see(state)).is_none_or(|it| it.id != shown.id)
    }

    /// Is what the model has in the hand a value of this field?
    fn holds(&self, id: FieldId) -> bool {
        match &self.model.draft {
            None => false,
            Some(Draft::Moment(_)) => id == MOMENT,
            Some(Draft::App(_)) => id == APPS,
            Some(Draft::Limits(_)) => id == LIMITS,
            Some(Draft::Level(draft)) => lines_of(id).contains(&draft.line),
            Some(Draft::Idle(draft)) => id == if draft.plugged { PLUGGED } else { ON_BATTERY },
        }
    }

    /// The model takes the value of a field in its hand, unless it has it already.
    fn take(&mut self, id: FieldId) {
        if self.holds(id) {
            return;
        }
        self.moved = false;
        let model = &mut self.model;
        match id {
            MOMENT => model.hold_moment(),
            APPS => model.hold_app(),
            LIMITS => model.hold_limits(true),
            LOW => model.hold_line(Line::Low),
            CRITICAL => model.hold_line(Line::Critical),
            RESERVE_AT => model.hold_line(Line::Hibernate),
            ON_BATTERY | PLUGGED => model.hold_idle(id == PLUGGED, Hand::Suspend),
            _ => {}
        }
    }

    /// The hand is empty again. This often happens together with something else, a press on
    /// another tab for example. The engine then does first what follows from that, and what is
    /// given back here last of all: a drawing made now would be an old one by then. So it
    /// gets only [`LET_GO`], tells that this has come, and the drawing is made then.
    fn lets_go(&mut self, id: FieldId) -> Act {
        (self.open, self.held) = (None, None);
        self.model.let_go();
        Act::Put(id, Value::Own(LET_GO.to_vec()))
    }

    /// Does what the owner wants, or says why not.
    pub(crate) fn wish(&mut self, wish: Wish) -> Vec<Act> {
        let was = self.model.last;
        let turn = self.model.wish(self.now(), wish);
        let refused = turn.asks.is_empty();
        let mut acts = self.after(vec![turn]);
        if self.model.last != was && !refused {
            // Whatever was said last is over: the line says what is under way.
            acts.push(Act::Quiet);
            if std::mem::take(&mut self.says_nothing) {
                // It would go on saying that nothing was done. A question that is still open
                // lets only this tone through.
                acts.push(Act::Say(Said::Own(self.rest), Tone::Why, Some(1)));
            }
        }
        acts
    }

    /// The daemon has told something.
    pub(crate) fn hears(&mut self, mut news: News) -> Vec<Act> {
        crate::heard::cut_all(&mut news);
        let turn = self.model.hear(self.now(), news);
        self.after_news(vec![turn])
    }

    /// The same as [`Self::after`], for what the owner has not done. When it takes away the
    /// field that is open, or the question, the line says so at once.
    fn after_news(&mut self, turns: Vec<Turn>) -> Vec<Act> {
        let was = match (self.state, self.open) {
            (CALIBRATE | RESERVE, _) => Some(Meant::Question(self.state)),
            (_, Some(MOMENT | APPS)) | (_, None) => None,
            (_, Some(id)) => Some(Meant::Field(id)),
        };
        let mut acts = self.after(turns);
        let is_gone = match was {
            Some(Meant::Question(_)) => !self.is_asking(),
            _ => self.open.is_none(),
        };
        let says = |act: &Act| matches!(act, Act::Say(..));
        if let Some(was) = was.filter(|_| is_gone && !acts.iter().any(says)) {
            acts.push(self.says_lost(was));
        }
        acts
    }

    /// What the owner was at is not there any more: why, and that nothing came of it. For a
    /// key that was meant for it.
    pub(crate) fn says_lost(&mut self, meant: Meant) -> Act {
        let text = match meant {
            Meant::Field(id) => self.lost_field(id),
            // It is asked still, but another thing.
            Meant::Question(state) if state == self.state && self.is_asking() => {
                self.words.fill("{} · nothing done", &[&self.is_over()])
            }
            Meant::Question(state) => {
                let why = self.model.why(match state {
                    RESERVE => Wish::Rest(Rest::Hibernate),
                    _ => Wish::Calibrate,
                });
                let why = why.map(|why| self.voice().why(why).text().to_string());
                self.words.fill(
                    "{} · nothing done",
                    &[&why.unwrap_or_else(|| self.is_over())],
                )
            }
            // The same row, but its button does something else.
            Meant::Row(row) if row == row_id(self.model.row) => {
                self.words.fill("{} · nothing done", &[&self.is_over()])
            }
            Meant::Row(_) | Meant::Nothing => {
                let row = self.voice().row(self.model.row);
                self.words.fill("{} is chosen now · nothing done", &[&row])
            }
            Meant::Button(id) => self.why_no_press(id).text().to_string(),
        };
        self.says_nothing = true;
        self.say(text, Tone::Why)
    }

    /// Why the first press on this button did nothing: it did something else just before.
    fn why_no_press(&self, id: CommandId) -> Reason {
        let row = self.model.row;
        // What is asked for on any other row can only change with the row.
        if matches!(id, GO | USE) && row != Which::Battery {
            let row = self.voice().row(row);
            let why = because!("{} is chosen now · nothing done");
            return self.words.because(why, [&row]);
        }
        let why = because!("It has changed · nothing done");
        self.words.because(why, [])
    }

    /// What a key would ask of the daemon that acts on this, whether that can be done now or
    /// not: a request that is under way, or a film that blocks sleeping, comes and goes, and
    /// the key means the same after it.
    pub(crate) fn would_ask(&self, engine: &Engine, meant: Meant) -> String {
        let model = &self.model;
        let want = |wish: Wish| format!("{:?}", model.want_of(wish));
        match meant {
            Meant::Button(id) => self.press_would_ask(engine, id),
            _ if self.home() != MAIN => want(Wish::Read),
            Meant::Nothing => String::new(),
            // Enter leaves the settings, wherever the list is.
            Meant::Row(_) if self.state == PREFS => String::new(),
            Meant::Row(row) => want(Self::act_of(row_of(row))),
            Meant::Question(CALIBRATE) => want(Wish::Calibrate),
            Meant::Question(_) => {
                let reserve = model.reserve();
                let at_once = reserve.is_some_and(|it| self.voice().is_below(it.at));
                format!("{reserve:?}, at once {at_once}")
            }
            Meant::Field(id) => self.field_would_ask(engine, id),
        }
    }

    /// The same for a press on a button, but nothing if it does no harm: it only reads, asks
    /// first, or cancels a countdown, which has to work at any time.
    fn press_would_ask(&self, engine: &Engine, id: CommandId) -> String {
        if id == YES {
            return self.would_ask(engine, Meant::Question(self.state));
        }
        let want = self.wish_of(id).and_then(|it| self.model.want_of(it));
        match want {
            None | Some(Want::Read | Want::Spare) => String::new(),
            Some(want) => format!("{want:?}"),
        }
    }

    /// The same for a field that has the marker.
    fn field_would_ask(&self, engine: &Engine, id: FieldId) -> String {
        let view = engine.view();
        let Some(field) = view.any_field(id).and_then(|at| view.fields.get(at)) else {
            return String::new();
        };
        let open = engine.edit().is_some();
        let asked = match (&field.control, open) {
            (Control::Switch { on }, _) => self.asked_by(id, &Value::Switch(!on)),
            // It is only opened. Of the limits it is told whose they are.
            (_, false) if id == LIMITS => return format!("opens {:?}", self.model.pack),
            (_, false) => return "opens".into(),
            (_, true) if is_own(id) => return format!("{:?}", self.model.draft_want()),
            (control, true) => self.asked_by(id, &control.value()),
        };
        match asked {
            Some(Asked::Wish(wish)) => format!("{:?}", self.model.want_of(wish)),
            Some(Asked::First) => "asks first".into(),
            Some(Asked::View) | None => "nothing".into(),
        }
    }

    /// Why a field is gone, and that nothing was saved.
    fn lost_field(&mut self, id: FieldId) -> String {
        let view = self.see(self.state);
        let field = view.fields.iter().find(|it| it.id == id);
        let why = field.filter(|it| it.off).and_then(|it| it.why);
        let why = match why {
            Some(why) => self.words.text(why),
            None if id == LIMITS && field.is_some() => self.voice().say("Another battery is shown"),
            None => self.is_over(),
        };
        let sentence = match id {
            // These are only read.
            MOMENT | APPS => "{} · nothing done",
            _ => "{} · nothing saved",
        };
        self.words.fill(sentence, &[&why])
    }

    /// Why something is not on the page any more, when nothing else is known of it.
    fn is_over(&self) -> String {
        let voice = self.voice();
        match self.home() {
            MAIN if self.model.battery.is_none() => voice.why(Why::NoBattery).text().to_string(),
            MAIN => voice.say("It has changed"),
            _ => voice.why(Why::Down).text().to_string(),
        }
    }

    /// The panel is opened: as a list, with the battery chosen.
    pub(crate) fn opens(&mut self) -> Vec<Act> {
        let turn = self.model.open(self.now());
        self.model.look_back(self.first.0);
        self.model.since(self.first.1);
        self.tabs = [Sheet::First; ROWS.len()];
        (self.asked, self.held, self.pointed) = (None, None, None);
        self.looks_for.clear();
        let mut acts = self.after(vec![turn]);
        let home = self.home();
        acts.extend([Act::Reset, Act::Show(home), Act::Fold(true)]);
        acts
    }

    /// The number that Alt V opens, or why there is none.
    fn number_here(&self) -> Result<FieldId, Reason> {
        let model = &self.model;
        let voice = self.voice();
        if model.page == Sheet::Levels {
            let limits = model.limits().is_some() && !model.is_calibrating();
            return Ok(if limits { LIMITS } else { LOW });
        }
        match model.row {
            Which::Rest(_) if !model.dozes() => Err(voice.why(Why::NoIdle)),
            Which::Rest(_) if model.battery.is_none() => Ok(PLUGGED),
            Which::Rest(_) => Ok(ON_BATTERY),
            _ => {
                let why = because!("No number to type on this page");
                Err(self.words.because(why, []))
            }
        }
    }

    /// Opens a number so that the next digit begins it anew.
    fn types(&mut self, engine: &Engine) -> Vec<Act> {
        let first = match self.number_here() {
            Ok(first) => first,
            Err(why) => return vec![self.say(why.text().to_string(), Tone::Why)],
        };
        let numbers = [LIMITS, LOW, CRITICAL, RESERVE_AT, WARN, ON_BATTERY, PLUGGED];
        let marked = engine.field_id().filter(|id| {
            let place = engine.view().any_field(*id);
            let off = place.is_none_or(|at| engine.view().fields[at].off);
            engine.focus() == Focus::Field && numbers.contains(id) && !off
        });
        let id = marked.unwrap_or(first);
        self.model.type_anew();
        let mut acts = Vec::new();
        if engine.edit().is_none() || marked.is_none() {
            acts.extend([Act::Fold(false), Act::Edit(id, true)]);
        }
        let unit = match id {
            ON_BATTERY | PLUGGED => "Type the minutes",
            WARN => "Type the seconds",
            _ => "Type the percent",
        };
        let says = self.words.label(unit);
        acts.push(Act::Say(Said::Own(says), Tone::Plain, None));
        acts
    }

    /// What a command asks for at once.
    fn wish_of(&self, id: CommandId) -> Option<Wish> {
        Some(match id {
            GO if self.home() != MAIN => Wish::Read,
            GO | USE => Self::act_of(self.model.row),
            AWAKE | AWAKE_TOO => Wish::Awake,
            PROTECT => Wish::Protect,
            LOCK => Wish::Rest(Rest::Lock),
            SUSPEND => Wish::Rest(Rest::Suspend),
            HIBERNATE => Wish::Rest(Rest::Hibernate),
            ONCE => Wish::Once,
            PAUSE => Wish::Pause,
            MEASURE if !self.stops() => return None,
            MEASURE | STOP | STOP_HINT => Wish::Stop,
            FOLLOW => Wish::Follow,
            AGAIN | AGAIN_HINT => Wish::Again,
            LEAVE | LEAVE_HINT => Wish::Drop,
            _ => return None,
        })
    }

    /// The panel's part of a command.
    fn run(&mut self, id: CommandId, engine: &Engine) -> Vec<Act> {
        let wish = match id {
            TYPE => return self.types(engine),
            YES => match (self.asked.take(), self.model.reserve()) {
                (Some(CALIBRATE), _) => Wish::Calibrate,
                (Some(RESERVE), Some(reserve)) => Wish::Reserve(Reserve {
                    on: true,
                    ..reserve
                }),
                _ => return Vec::new(),
            },
            NO => {
                self.asked = None;
                return Vec::new();
            }
            _ => match self.wish_of(id) {
                Some(wish) => wish,
                None => return Vec::new(),
            },
        };
        self.wish(wish)
    }

    /// A field is to have this value.
    fn saved(&mut self, id: FieldId, value: &Value) -> Vec<Act> {
        let waits = if self.model.gone.is_some() {
            Some("The service is away · Enter again soon")
        } else if self.is_saving(id) {
            Some("Still saving · Enter again soon")
        } else {
            None
        };
        if let Some(why) = waits.filter(|_| is_own(id) || id == WARN) {
            // It stays in the hand: the engine goes on with the edit if the field is opened
            // again before the save is answered. A field that waits (`Field::wait`) would do
            // the same, but the engine keeps that as it was when the field was opened.
            let why = self.words.say(why);
            let said = self.say(why, Tone::Why);
            return vec![Act::Edit(id, true), said];
        }
        self.open = None;
        self.held = None;
        if is_own(id) {
            let want = self.model.draft_want();
            self.model.let_go();
            let wish = match want {
                Some(Want::Limits(_, resume, stop)) => Wish::Limits(resume, stop),
                Some(Want::Levels(levels)) => Wish::Levels(levels),
                Some(Want::Reserve(reserve)) => Wish::Reserve(reserve),
                Some(Want::Idle(idle)) => Wish::Idle(idle),
                _ => return self.redrawn(),
            };
            return self.wish(wish);
        }
        match self.wanted(id, value) {
            Some(Asked::Wish(wish)) => self.wish(wish),
            Some(Asked::First) => {
                // Not before the question is answered.
                vec![
                    Act::Put(id, Value::Switch(false)),
                    Act::Go(Goto::State(RESERVE)),
                ]
            }
            Some(Asked::View) => {
                let turn = self.model.pass(self.now());
                self.after(vec![turn])
            }
            None => self.redrawn(),
        }
    }

    /// Is an earlier value of this field, or of one that is saved with it, on its way?
    pub(crate) fn is_saving(&self, id: FieldId) -> bool {
        self.model.is_busy(match id {
            ON_BATTERY | PLUGGED => Kind::Idle,
            LOW | CRITICAL => Kind::Levels,
            RESERVE_AT | WARN => Kind::Reserve,
            LIMITS => Kind::Battery,
            _ => return false,
        })
    }

    /// What a value asks for. What only changes the view is changed at once.
    fn wanted(&mut self, id: FieldId, value: &Value) -> Option<Asked> {
        match (id, value) {
            (RANGE | FIRST_RANGE, Value::Pick(Some(to))) => {
                let range = RANGES.get(to.0 as usize)?.0;
                if id == FIRST_RANGE {
                    self.first.0 = range;
                }
                self.pointed = None;
                self.model.look_back(range);
                Some(Asked::View)
            }
            (PERIOD | FIRST_PERIOD, Value::Pick(Some(to))) => {
                let period = PERIODS.get(to.0 as usize)?.0;
                if id == FIRST_PERIOD {
                    self.first.1 = period;
                }
                self.pointed = None;
                self.model.since(period);
                Some(Asked::View)
            }
            (PACK, Value::Pick(Some(to))) => {
                let pack = self.pack_at(*to)?;
                self.model.show_pack(pack);
                Some(Asked::View)
            }
            _ => self.asked_by(id, value),
        }
    }

    /// The same for what the daemon is asked. Nothing is changed.
    fn asked_by(&self, id: FieldId, value: &Value) -> Option<Asked> {
        let model = &self.model;
        let levels = model.levels();
        let reserve = model.reserve();
        let level = |change: &dyn Fn(&mut Levels)| {
            let mut to = levels?;
            change(&mut to);
            (Some(to) != levels).then_some(Asked::Wish(Wish::Levels(to)))
        };
        let times = model.times();
        let idle = |change: &dyn Fn(&mut Idle)| {
            let mut to = times?;
            change(&mut to);
            (Some(to) != times).then_some(Asked::Wish(Wish::Idle(to)))
        };
        match (id, value) {
            (FULL, Value::Switch(on)) => level(&|it| it.full = *on),
            (LOW_ON, Value::Switch(on)) => level(&|it| it.low.on = *on),
            (CRITICAL_ON, Value::Switch(on)) => level(&|it| it.critical.on = *on),
            (LOW_DOES, Value::Pick(Some(to))) => level(&|it| it.low.does = does_at(to.0)),
            (CRITICAL_DOES, Value::Pick(Some(to))) => level(&|it| it.critical.does = does_at(to.0)),
            (RESERVE_ON, Value::Switch(on)) => match (reserve?, *on) {
                (now, on) if now.on == on => None,
                (_, true) => Some(Asked::First),
                (now, _) => {
                    let to = Reserve { on: false, ..now };
                    Some(Asked::Wish(Wish::Reserve(to)))
                }
            },
            (WARN, Value::Number(Some(to))) => {
                let now = reserve?;
                let warn = u32::try_from(*to).ok()?;
                let to = Reserve { warn, ..now };
                (to != now).then_some(Asked::Wish(Wish::Reserve(to)))
            }
            (SAME, Value::Switch(on)) => idle(&|it| it.same = *on),
            (LID, Value::Pick(Some(to))) => {
                let lid = LIDS.get(to.0 as usize)?.0;
                idle(&|it| it.lid = lid)
            }
            (_, Value::Switch(on)) => {
                let (_, tune, _) = TUNES.iter().find(|it| it.0 == id)?;
                let tunes = self.model.modes.as_ref()?.tunes;
                let now = tune_of(&tunes, *tune)?;
                (now != *on).then_some(Asked::Wish(Wish::Tune(*tune, *on)))
            }
            _ => None,
        }
    }

    fn pack_at(&self, option: OptionId) -> Option<PackId> {
        let packs = &self.model.battery.as_ref()?.packs;
        Some(packs.get(option.0 as usize)?.id)
    }

    /// The hand is on a picture.
    fn dragged(&mut self, id: FieldId, grip: Grip, first: bool) -> Vec<Act> {
        let at = (grip.point.x as f32, grip.y as f32);
        let mut acts = Vec::new();
        if first {
            self.held = Some(self.takes(id, at, &mut acts));
        }
        match self.held {
            None | Some(Held::Dead) => return acts,
            Some(Held::Reads) => self.reads(id, at),
            // It has not moved yet.
            Some(_) if first => {}
            Some(Held::Line(_)) if vessel::is_beside(at.0) => self.model.put_back(),
            Some(Held::Line(off)) => {
                self.model.drag_line(vessel::charge_at(
                    at.1,
                    off,
                    vessel::unit_in(self.high.get()),
                ));
            }
            Some(Held::Handle(_)) if lane::is_beside(at.1) => self.model.put_back(),
            Some(Held::Handle(off)) => {
                self.model.drag_idle(sleep::step_at(at.0 - off));
            }
        }
        acts.extend(self.redrawn());
        acts
    }

    /// What the hand takes hold of.
    fn takes(&mut self, id: FieldId, at: (f32, f32), acts: &mut Vec<Act>) -> Held {
        match id {
            MOMENT | APPS => Held::Reads,
            ON_BATTERY | PLUGGED => {
                let plugged = id == PLUGGED;
                let voice = self.voice();
                let Some(hand) = sleep::taken(voice, plugged, &DARK, at) else {
                    return Held::Dead;
                };
                let handles = sleep::handles(voice, plugged, &DARK);
                let (one, two) = handles.map_or((at.0, None), |it| it.places());
                let x = match hand {
                    Hand::Suspend => one,
                    Hand::Hibernate => two.unwrap_or(one),
                };
                self.model.hold_idle(plugged, hand);
                Held::Handle(at.0 - x)
            }
            _ => match taken(&self.model, id, at, self.high.get()) {
                Some(Taken::Number(line)) => {
                    // A press on a number opens it for typing.
                    self.model.hold_line(line);
                    self.model.type_anew();
                    acts.push(Act::Stay);
                    acts.extend(self.redrawn());
                    Held::Dead
                }
                Some(Taken::Line(line, off)) => {
                    self.model.hold_line(line);
                    Held::Line(off)
                }
                None => Held::Dead,
            },
        }
    }

    /// The hand, or the pointer, goes over what can only be read.
    fn reads(&mut self, id: FieldId, at: (f32, f32)) {
        match self.under(id, at) {
            Some(Pointed::Moment(place)) => self.model.point_at_moment(place),
            Some(Pointed::App(place)) => self.model.point_at_app(place),
            None => {}
        }
    }

    /// What is under a place of a picture.
    fn under(&self, id: FieldId, at: (f32, f32)) -> Option<Pointed> {
        match id {
            MOMENT if history::is_on(self.voice(), at.1) => {
                let place = history::place_at(self.voice(), &DARK, at)?;
                Some(Pointed::Moment(place))
            }
            APPS => match self.model.sums() {
                Sums::Known(sum) => energy::at(at.1, sum.rows, self.high.get()).map(Pointed::App),
                _ => None,
            },
            _ => None,
        }
    }

    /// The pointer is over a picture, or over none. Says whether that is seen.
    pub(crate) fn points(&mut self, over: Option<(FieldId, Over)>) -> bool {
        let was = self.pointed;
        let over = over.filter(|_| self.open.is_none());
        let at = |grip: Over| (grip.x as f32, grip.y as f32);
        self.pointed = over.and_then(|(id, grip)| self.under(id, at(grip)));
        was != self.pointed
    }

    /// Another row is chosen, or another tab.
    fn turned(&mut self, row: Which, page: Sheet) -> Option<Act> {
        self.pointed = None;
        self.tabs[row_place(row)] = page;
        let turn = self.model.turn_to(self.now(), row, page);
        self.send(turn)
    }

    // ---- The clock ----

    pub(crate) fn at(&mut self, now: u64) {
        self.ms = self.ms.max(now);
    }

    pub(crate) fn due(&self) -> Option<u64> {
        let source = self.source.due();
        [self.model.due(), source].into_iter().flatten().min()
    }

    /// Time has passed.
    pub(crate) fn passes(&mut self, now: u64) -> Vec<Act> {
        self.at(now);
        let mut turns = Vec::new();
        for mut news in self.source.pass(self.ms) {
            crate::heard::cut_all(&mut news);
            turns.push(self.model.hear(self.now(), news));
        }
        turns.push(self.model.pass(self.now()));
        self.after_news(turns)
    }
}

/// What a new value of a field leads to.
enum Asked {
    Wish(Wish),
    /// To the question before it.
    First,
    /// Only another view.
    View,
}

/// The key of a picture, if it is one.
fn move_key(key: Key) -> Option<Move> {
    Some(match key {
        Key::Left => Move::Left,
        Key::Right => Move::Right,
        Key::Up => Move::Up,
        Key::Down => Move::Down,
        Key::Home => Move::Home,
        Key::End => Move::End,
        Key::Backspace => Move::Back,
        Key::Char(letter) => Move::Digit(char::from_u32(letter)?.to_digit(10)?),
        _ => return None,
    })
}

impl Host for Battery {
    fn draw(&mut self, state: StateId) -> View {
        self.state = state;
        // What is open in the new drawing is told again.
        self.open = None;
        self.held = None;
        if state == CALIBRATE || state == RESERVE {
            self.asked = Some(state);
        }
        self.chosen = (self.home() == MAIN).then_some(self.model.row);
        self.rows = Self::shown(&self.make_rows());
        let view = self.see(state);
        self.drawn = Drawn::of(&view, &self.words);
        view
    }

    fn hear(&mut self, engine: &Engine, effect: &Effect) -> Vec<Act> {
        self.look_at(engine);
        match effect {
            Effect::Row(id) => {
                let row = row_of(*id);
                let page = self.tabs[row_place(row)];
                return self.turned(row, page).into_iter().collect();
            }
            Effect::Tab(id) => {
                if let Some(page) = sheet_of(*id) {
                    let said = self.turned(self.model.row, page);
                    let mut acts = self.redrawn();
                    acts.extend(said);
                    return acts;
                }
            }
            Effect::Sifted(_) => {
                let typed = folded(&string(engine.search().0));
                let word = typed.split_whitespace().next();
                self.looks_for = word.unwrap_or_default().into();
            }
            // The page was left with something in the hand, and it is not there any more.
            Effect::IsShown { now, .. }
                if self.model.draft.is_some()
                    && ![PREFS, CALIBRATE, RESERVE].contains(now)
                    && engine.edit().is_none() =>
            {
                let mut acts = vec![Act::Forget];
                let numbers = [MOMENT, APPS, LIMITS, LOW, CRITICAL, RESERVE_AT];
                let all = numbers.into_iter().chain([ON_BATTERY, PLUGGED]);
                acts.extend(
                    all.filter(|id| self.holds(*id))
                        .last()
                        .map(|id| self.lets_go(id)),
                );
                return acts;
            }
            Effect::Command { id, .. } => return self.run(*id, engine),
            Effect::LookAgain => {
                let mut acts = self.wish(Wish::Read);
                if self.model.is_busy(Kind::Read) {
                    // Else the engine would say that all is up to date already.
                    acts.push(Act::Say(Said::Own(self.rest), Tone::Busy, Some(1)));
                }
                return acts;
            }
            Effect::Save(id, value) => return self.saved(*id, value),
            Effect::Editing(id) => {
                self.open = Some(*id);
                self.pointed = None;
                // What it was left with came with that press, if the page still had it then.
                self.stale = self.stale.filter(|stale| stale != id);
                self.touched = self.is_touched(engine, *id);
                if is_own(*id) {
                    self.take(*id);
                    return self.redrawn();
                }
                if self.is_gone(engine, *id) {
                    // A question gave back what was chosen before it.
                    self.open = None;
                    let mut acts = vec![Act::Edit(*id, false)];
                    acts.extend(self.redrawn());
                    return acts;
                }
            }
            Effect::Discarded(id) | Effect::DraftLost(id) => {
                (self.open, self.held) = (None, None);
                if is_own(*id) {
                    return vec![self.lets_go(*id)];
                }
                // The engine gives back what was there when it was opened, which may be old.
                // What follows from the same press comes first, as in `lets_go`.
                let view = engine.view();
                if let Some(at) = view.any_field(*id) {
                    self.stale = Some(*id);
                    return vec![Act::Put(*id, view.fields[at].control.value())];
                }
            }
            Effect::Changed(id, _) if self.stale == Some(*id) => {
                self.stale = None;
                return self.redrawn();
            }
            Effect::Changed(id, _) if self.open == Some(*id) && !is_own(*id) => {
                self.touched = self.is_touched(engine, *id);
            }
            Effect::Changed(_, Value::Own(value)) if *value == LET_GO => return self.redrawn(),
            // Enter on a number that cannot be: it stays in the hand, and the line says why.
            Effect::Invalid(id) => return vec![Act::Edit(*id, true)],
            Effect::OwnKey { key, shift, .. } => {
                if let Some(key) = move_key(*key)
                    && self.model.key(key, *shift)
                {
                    // What is in the hand is said instead of whatever stands in the line.
                    let mut acts = vec![Act::KeyUsed];
                    acts.extend(self.redrawn());
                    let typed = matches!(key, Move::Digit(_) | Move::Back);
                    if let Some(draft) = self.voice().draft().filter(|_| typed) {
                        let said = Said::Own(self.words.keep(draft));
                        acts.push(Act::Say(said, Tone::Plain, Some(1)));
                    }
                    return acts;
                }
            }
            Effect::Dragged { field, grip, first } => return self.dragged(*field, *grip, *first),
            Effect::Cancelled => self.asked = None,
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
