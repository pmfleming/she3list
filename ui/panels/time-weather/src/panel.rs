//! The panel's part of the engine: what it hands over to be shown, and what it does
//! with what the engine tells. Everything it knows is in [`Model`]; how it looks is in
//! [`crate::face`].
//!
//! There is one way from a change to the screen. Whatever happens, by a key or by the
//! daemon, goes to the model, which gives back a [`Turn`]. [`TimeWeather::after`] sends
//! what is asked, and answers the engine with the acts that bring its drawing up to
//! date.

use std::cell::Cell;

use frame::parts::*;
use frame::text::{folded, folded_letters};
use frame::words::{Instead, Words};
use kit::because;
use kit::reason::Reason;
use kit::seam::Grip as Over;
use kit_core::core::engine::{Engine, Focus};
use kit_core::core::field::{Control, Field, Value, Zone};
use kit_core::core::find::Row;
use kit_core::core::ids::{CommandId, FieldId, Label, RowId, StateId};
use kit_core::core::input::{Act, Effect, Grip, Key};
use kit_core::core::say::{Say as Said, Tone};
use kit_core::core::view::{
    Bar, Chord, Goto, Homes, Look, Panel, Place, Question, Role, SearchBox, Shape, StateFacts, View,
};
use kit_core::desk::Host;
use kit_core::desk::words::{Texts, letters, string};
use time_weather_core::date::{local, minute, time_of};
use time_weather_core::find::Net;
use time_weather_core::model::{City, Doing, Model, Tab};
use time_weather_core::news::Turn;
use time_weather_core::seam::{CityId, News, Now};
use time_weather_core::shift::{Hit, MoveKey};
use time_weather_core::show::{Colour, Say, Stage, Why, Wish};
use time_weather_core::sky::{weather, when};

use crate::face::has_weather;
use crate::ground::{HEIGHT, LEADER, WIDTH};
use crate::ids::*;
use crate::land;
use crate::said::{Voice, hour};
use crate::sight::Memory;
use crate::source::Source;

/// So many messages are kept.
const KEPT: usize = 100;
/// The hand has moved when it is this far from where it took hold.
const MOVED: f32 = 4.;
/// It lets the picture go when it is this far above or below it, to the left, to the
/// right.
const AWAY: (f32, f32, f32) = (60., 120., 60.);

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
    /// What has the marker.
    pub focus: Option<Focus>,
    /// A field is open.
    pub editing: bool,
    /// Saved cities in the list.
    pub saved: usize,
    /// All of them.
    pub all: usize,
}

/// The rows as the engine has them: who, and under what heading.
type Shown = Vec<(u32, u32)>;

/// The hand on a picture.
#[derive(Clone, Copy)]
struct Held {
    /// It took hold where there is nothing to hold.
    dead: bool,
    /// Where it took hold.
    x: f32,
    /// On the days, not on the hours.
    days: bool,
    /// On this city.
    city: Option<CityId>,
    /// On this moment or day.
    hit: Option<Hit>,
    /// It has moved.
    moved: bool,
}

/// The Time and weather panel.
pub struct TimeWeather {
    pub(crate) model: Model,
    pub(crate) words: Words,
    pub(crate) notes: Vec<Note>,
    pub(crate) seen: Cell<Seen>,
    pub(crate) memory: Memory,
    /// The city that the question is about.
    pub(crate) asked: Option<CityId>,
    /// The state that was drawn last.
    pub(crate) state: StateId,
    source: Box<dyn Source>,
    rows: Shown,
    chosen: Option<CityId>,
    /// The field that is being edited.
    open: Option<FieldId>,
    held: Option<Held>,
    /// The city under the pointer in the picture of the time.
    pointed: Option<CityId>,
    ms: u64,
    /// Two labels for sentences that are made when they are drawn.
    rest: Label,
    help: Label,
}

impl Texts for TimeWeather {
    fn text(&self, label: Label) -> String {
        if label == self.rest {
            self.at_rest()
        } else if label == self.help {
            let pointed = self.pointed_city();
            pointed.unwrap_or_else(|| self.voice().picture(self.open.is_some()))
        } else {
            self.words.text(label)
        }
    }
    fn title(&self) -> String {
        self.words.say("Time and weather")
    }
}

impl TimeWeather {
    /// The panel, which has heard nothing yet. `instead` has other words for its own.
    pub fn new(source: Box<dyn Source>, instead: Instead) -> Self {
        let mut words = Words::new(instead);
        let rest = words.keep("the sentence at rest".into());
        let help = words.keep("the help of the picture".into());
        let utc = source.utc(0);
        Self {
            model: Model::new(Now { ms: 0, utc }),
            words,
            notes: Vec::new(),
            seen: Cell::default(),
            memory: Memory::default(),
            asked: None,
            state: NEW,
            source,
            rows: Vec::new(),
            chosen: None,
            open: None,
            held: None,
            pointed: None,
            ms: 0,
            rest,
            help,
        }
    }

    /// The panel's fixed facts.
    pub fn facts() -> Panel {
        let states = [MAIN, NEW, DOWN, NOTHING, PREFS, REMOVE];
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
            // The forecasts are read while everything stays usable: nothing changes but
            // the line at the bottom.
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
    fn now(&self) -> Now {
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
            Stage::Cities => MAIN,
        }
    }

    /// The city that a page is about, if there is one.
    pub(crate) fn here(&self, state: StateId) -> Option<&City> {
        match state {
            NOTHING => None,
            _ if self.home() == MAIN => self.model.this(),
            _ => None,
        }
    }

    /// What there is to say of the city under the pointer.
    fn pointed_city(&self) -> Option<String> {
        let city = self.model.city(self.pointed?)?;
        Some(self.voice().about(city, self.model.moment()))
    }

    /// The sentence while there is nothing else to say.
    fn at_rest(&self) -> String {
        if let Some(says) = self.pointed_city() {
            return says;
        }
        let seen = self.seen.get();
        let all = if self.state == NOTHING { 0 } else { seen.all };
        let voice = self.voice();
        voice.bottom(self.model.bottom(all).say, || {
            voice.found(self.because(), seen.saved)
        })
    }

    /// Why the search has found the chosen city, if its name does not show it.
    fn because(&self) -> Option<String> {
        let city = self.model.this()?;
        let words = folded(&string(&self.model.find.words));
        let word = words.split_whitespace().next()?;
        let told = &city.told;
        if folded(&string(&told.name)).contains(word) {
            return None;
        }
        let voice = self.voice();
        let begins = |text: &str| {
            let mut parts = text.split_whitespace();
            parts.any(|part| folded(part).starts_with(word))
        };
        let has = |text: &str| folded(text).contains(word);
        if let Some(air) = self.model.row(city).air {
            let weather = weather(air.code);
            let sky = voice.sky(weather);
            if begins(&sky) || begins(&voice.sky_words(weather)) {
                return Some(self.words.fill("{} there now", &[&sky]));
            }
        }
        let zone = string(&told.zone).replace('_', " ");
        let places = [
            ("Region {}", string(&told.region)),
            ("{}", string(&told.country)),
            ("Zone {}", zone),
            ("Zone {}", string(&told.short)),
        ];
        let place = places.iter().find(|(_, text)| has(text));
        if let Some((sentence, text)) = place {
            return Some(self.words.fill(sentence, &[text]));
        }
        if told.home && begins(&self.words.say("home")) {
            return Some(self.words.say("Home"));
        }
        let here = begins(&self.words.say("here current"));
        if here && self.model.is_doubted(city.id) {
            Some(self.words.say("Perhaps you are here"))
        } else if here && self.model.is_here(city.id) {
            Some(self.words.say("You are here"))
        } else {
            None
        }
    }

    // ---- What the engine is told ----

    fn row_of(&self, city: &City) -> Row {
        let told = &city.told;
        let model = &self.model;
        let found = model.is_found(city.id);
        let zone = string(&told.zone).replace('_', " ");
        let mut text = vec![
            string(&told.name),
            string(&told.region),
            string(&told.country),
            zone,
            string(&told.short),
        ];
        let mut words = String::new();
        if found {
            // It has these words, though perhaps in a way that only the daemon knows.
            text.push(string(&model.find.brought));
        } else {
            let voice = self.voice();
            let air = model.row(city).air;
            let sky = air.map(|air| weather(air.code));
            let sky = sky.map(|it| [voice.sky(it), voice.sky_words(it)].join(" "));
            let home = told.home.then(|| self.words.say("home"));
            let here = model.is_here(city.id) || model.is_doubted(city.id);
            let here = here.then(|| self.words.say("here current"));
            let all = [sky, home, here].into_iter().flatten();
            words = all.collect::<Vec<_>>().join(" ");
        }
        let name = folded_letters(&string(&told.name));
        Row {
            id: RowId(city.id.0),
            name,
            text: folded_letters(&text.join(" ")),
            words: words.split_whitespace().map(folded_letters).collect(),
            kinds: Vec::new(),
            away: false,
            helper: false,
            allowed: true,
            leads_to: Some(MAIN),
            enter: None,
            heading: u32::from(found),
            place: 0,
            hidden: false,
        }
    }

    /// The rows there are, those that nothing finds included.
    fn make_rows(&self) -> Vec<Row> {
        if self.home() != MAIN {
            return Vec::new();
        }
        let all = self.model.cities.iter().chain(&self.model.found);
        all.map(|it| self.row_of(it)).collect()
    }

    fn shown(rows: &[Row]) -> Shown {
        rows.iter().map(|row| (row.id.0, row.heading)).collect()
    }

    /// Why the core says no, for a label.
    fn why(&mut self, wish: Wish) -> Option<Label> {
        let why = self.model.why(wish)?;
        let why = self.voice().why(why);
        Some(self.words.keep_reason(why))
    }

    /// The same, but not because something else is under way: that passes, and a
    /// switch that dims for a second only flickers. A press says why.
    fn why_for_long(&mut self, wish: Wish) -> Option<Label> {
        match self.model.why(wish) {
            Some(Why::Busy(_)) => None,
            _ => self.why(wish),
        }
    }

    /// Why the large button does nothing now.
    pub(crate) fn why_not_go(&self) -> Option<Reason> {
        let voice = self.voice();
        if self.home() == DOWN {
            return None;
        }
        let Some(city) = self.model.this() else {
            return self.model.why(Wish::Save).map(|why| voice.why(why));
        };
        if !city.told.saved {
            return self.model.why(Wish::Save).map(|why| voice.why(why));
        }
        self.why_not_move()
    }

    /// Why the picture cannot be opened.
    fn why_not_move(&self) -> Option<Reason> {
        if self.home() == DOWN {
            return Some(self.voice().why(Why::Down));
        }
        let Some(city) = self.model.this() else {
            return self.model.why(Wish::Now).map(|why| self.voice().why(why));
        };
        let because = match self.model.tab {
            _ if self.model.can_move() => return None,
            Tab::Time => because!("Its clock is not known"),
            Tab::Weather if self.model.is_found(city.id) => because!("Save it first: Alt A"),
            Tab::Weather if has_weather(city, self.model.minute()) => return None,
            Tab::Weather => match time_weather_core::sky::forecast(&city.told) {
                Some(_) => because!("No hours known to move along"),
                None => because!("No forecast yet"),
            },
        };
        Some(self.words.because(because, []))
    }

    fn see(&mut self, state: StateId) -> View {
        let home = self.home();
        let settings = state == PREFS;
        let bare = state == NOTHING || home != MAIN;
        let rows = if state == NOTHING {
            Vec::new()
        } else {
            self.make_rows()
        };
        let mut view = View {
            // The panel opens as a list; the page is one key away.
            shape: if settings || state == REMOVE {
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
            selected: self.model.chosen.map(|it| RowId(it.0)),
            no_selection: bare,
            fields: Vec::new(),
            commands: Vec::new(),
            tabs: Vec::new(),
            open_tab: None,
            question: None,
            countdown: None,
            bar: self.bar(),
            // The tab belongs to the panel, not to a city: another city shows the same.
            context: (!settings).then_some(1),
            homes: self.homes(),
            start_on: None,
        };
        self.everywhere(&mut view);
        if settings {
            self.settings(&mut view);
        } else {
            self.page(bare, state == NOTHING, &mut view);
        }
        if state == REMOVE {
            self.ask_to_remove(&mut view);
        }
        view
    }

    fn homes(&self) -> Homes {
        Homes {
            after_settings: Some(self.home()),
            after_nothing: Some(self.home()),
        }
    }

    fn bar(&self) -> Bar {
        let seen = self.seen.get();
        let all = if self.state == NOTHING { 0 } else { seen.all };
        let bottom = self.model.bottom(all);
        let holds = matches!(
            bottom.say,
            Say::Down
                | Say::Doing(_)
                | Say::Reading
                | Say::Doubt(_)
                | Say::Paused
                | Say::NoNetwork
                | Say::NotSearched
        );
        Bar {
            says: self.rest,
            at_rest: true,
            tone: match bottom.colour {
                Colour::Plain => Tone::Plain,
                Colour::Busy => Tone::Busy,
                Colour::Warn => Tone::Warn,
                Colour::Bad => Tone::Err,
            },
            holds,
            runs: bottom.colour == Colour::Busy,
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
        let why = self.why_for_long(Wish::Automatic);
        let place = self.model.place;
        let automatic = self.model.is_automatic();
        // What is being done at the moment is said by the status line.
        let switch = if place.paused || place.doubt.is_some() {
            self.words.say("Find your place by itself again")
        } else if !automatic {
            self.words.say("Find your place by itself")
        } else {
            let here = self.model.here().map(|it| self.voice().name(it));
            self.words
                .fill("Keep {} by hand", &[&here.unwrap_or_default()])
        };
        let down = self.home() == DOWN;
        let old = self.words.why(because!("The service does not answer"));
        let where_ = match down {
            true => old,
            false => self
                .words
                .why(because!("Search and save a place, then Alt C")),
        };
        let resume = match (down, automatic) {
            (true, _) => old,
            (_, true) => self.words.why(because!("Already found by itself")),
            _ => self.words.why(because!("Alt W finds your place by itself")),
        };
        let w = &mut self.words;
        let switch = w.keep(switch);
        let mut last = [
            command(w, WHERE, alt('l'), Place::Page, "Another place").asleep(Some(where_)),
            command(
                w,
                RESUME,
                alt('u'),
                Place::Page,
                "Find your place by itself",
            )
            .asleep(Some(resume)),
        ];
        for command in &mut last {
            command.direct = true;
        }
        view.commands.extend([
            command(w, LOOK, Chord::F(5), Place::Top, "Read the forecasts again").role(Role::Look),
            named(AUTOMATIC, alt('w'), Place::Top, switch).asleep(why),
            command(
                w,
                GEAR,
                Chord::AltEnter,
                Place::Top,
                "Settings of time and weather",
            )
            .role(Role::Settings),
            // These two only stand in the line at the bottom; the keys are those of the
            // page.
            command(w, SAVE_HINT, alt('a'), Place::Bar, "Save"),
            command(w, NOW_HINT, alt('n'), Place::Bar, "now"),
        ]);
        view.commands.extend(last);
    }

    /// The page, or what stands in its place.
    fn page(&mut self, bare: bool, nothing: bool, view: &mut View) {
        let down = self.home() == DOWN;
        let city = self.here(if nothing { NOTHING } else { MAIN });
        let name = city.map(|it| self.voice().name(it)).unwrap_or_default();
        let found = city.is_some_and(|it| !it.told.saved);
        let is_here = city.is_some_and(|it| self.model.is_here(it.id));
        let id = city.map(|it| it.id);
        let page = Place::Page;
        // The search keeps the city it was begun on; the page shows none.
        let looking = self.model.find.net == Net::Looking;
        let none = match (down, nothing, looking) {
            (true, ..) => Some(because!("The service does not answer")),
            (_, true, true) => Some(because!("Still looking")),
            (_, true, false) => Some(because!("No city found")),
            _ => None,
        };
        let none = none.map(|because| self.words.why(because));
        if nothing && !down {
            let w = &mut self.words;
            let mut clear = command(w, CLEAR, Chord::None, page, "Clear the search")
                .role(Role::ClearSearch)
                .asleep(looking.then(|| w.why(because!("Still looking"))))
                .main();
            clear.on_esc = true;
            view.commands.push(clear);
        } else {
            let go = if down {
                self.words.label("Ask the service again")
            } else if found {
                self.words.sentence("Save {}", &[&name])
            } else {
                self.words.label("Move the time")
            };
            // Never asleep: in the list Enter opens the page in any case.
            view.commands.push(named(GO, Chord::None, page, go).main());
        }
        self.hidden_keys(none, &name, found, down, view);
        self.seats(none, (&name, id, is_here), view);
        if !bare {
            self.rows_that_add(view);
        }
        let w = &mut self.words;
        view.tabs = vec![
            tab(w, TIME, Chord::None, "Time", none),
            tab(w, WEATHER, Chord::F(7), "Weather", none),
        ];
        view.open_tab = Some(match self.model.tab {
            Tab::Time => TIME,
            Tab::Weather => WEATHER,
        });
        if !bare {
            view.fields = self.fields();
        }
    }

    /// Keys that have no button of their own, or the same as the large one.
    fn hidden_keys(
        &mut self,
        none: Option<Label>,
        name: &str,
        found: bool,
        down: bool,
        view: &mut View,
    ) {
        let page = Place::Page;
        let move_it = none.or_else(|| {
            let why = self.why_not_move()?;
            Some(self.words.keep_reason(why))
        });
        let save = none.or_else(|| {
            // What is saved needs no second saving.
            (!found).then(|| {
                self.words
                    .why(because!("Type a name, then save what is found"))
            })
        });
        let again = (!down).then(|| {
            let automatic = self.model.is_automatic();
            self.words.why(if automatic {
                because!("Already found by itself")
            } else {
                because!("Alt W finds your place by itself")
            })
        });
        let w = &mut self.words;
        let save_name = w.sentence("Save {}", &[name]);
        let mut all = [
            command(w, MOVE, alt('t'), page, "Move the time").asleep(move_it),
            named(SAVE, alt('a'), page, save_name).asleep(save),
            command(w, AGAIN, alt('r'), page, "Ask the service again").asleep(again),
        ];
        for command in &mut all {
            command.direct = true;
        }
        view.commands.extend(all);
    }

    /// The four buttons beside the large one.
    fn seats(
        &mut self,
        none: Option<Label>,
        (name, id, is_here): (&str, Option<CityId>, bool),
        view: &mut View,
    ) {
        let page = Place::Page;
        let now = none.or_else(|| self.why(Wish::Now));
        let here = none.or_else(|| self.why(Wish::Here));
        // The place can be looked for while no city is found.
        let silent = none.filter(|_| self.home() == DOWN);
        let find = silent.or_else(|| self.why(Wish::Look));
        let drop = none.or_else(|| match id {
            Some(id) => self.why(Wish::Remove(id)),
            None => self.why(Wish::Save),
        });
        let w = &mut self.words;
        let set = if is_here {
            w.sentence("Keep {} as my place by hand", &[name])
        } else {
            w.sentence("Set {} as my place · clock follows", &[name])
        };
        let remove = w.sentence("Remove {}", &[name]);
        let mut back = command(w, BACK_TO_NOW, alt('n'), page, "Back to now").asleep(now);
        // Escape lets the moved time go before it closes the panel.
        back.on_esc = now.is_none();
        back.direct = true;
        view.commands.extend([
            back,
            named(HERE, alt('c'), page, set).asleep(here),
            command(w, FIND, alt('e'), page, "Find your place once more").asleep(find),
            named(DROP, alt('d'), page, remove)
                .asleep(drop)
                .to(Goto::State(REMOVE)),
        ]);
    }

    /// The plus on the row of each found city.
    fn rows_that_add(&mut self, view: &mut View) {
        let found = self.model.found.iter();
        // With its region and country, as on its row: there can be many of one name, and the
        // button over the page saves one of them too.
        let whole = |it: &City| {
            let (name, place) = (string(&it.told.name), self.voice().whereabouts(&it.told));
            (it.id.0, [name, place])
        };
        let found: Vec<_> = found.map(whole).collect();
        for (id, [name, place]) in found {
            let label = self.words.sentence("Save {}, {}", &[&name, &place]);
            // Not a command of the row: the engine knows those of the chosen row only.
            let place = Place::Bar;
            let id = CommandId(ADD.saturating_add(id));
            view.commands.push(named(id, Chord::None, place, label));
        }
    }

    /// The two pictures. Neither is saved: a moved time is only looked at.
    fn fields(&mut self) -> Vec<Field> {
        let Some(city) = self.model.this() else {
            return Vec::new();
        };
        let time = city.told.clock.is_some();
        let weather =
            !self.model.is_found(city.id) && has_weather(city, self.model.minute()) && time;
        let (clock, hours) = (self.moved_to(CLOCK), self.moved_to(HOURS));
        let help = self.help;
        let w = &mut self.words;
        let keep = w.label("keep");
        let mut picture = |id, name, tab, value: String| {
            let control = Control::Own {
                value: letters(&value),
                editing: 0,
                up_down: true,
                left_right: true,
                said: None,
            };
            let mut it = field(w, id, name, Zone::Tab(tab), control);
            it.help = Some(help);
            it.does = Some(keep);
            it.acts = true;
            it.tab_keeps = true;
            it
        };
        let mut all = Vec::new();
        if time {
            all.push(picture(CLOCK, "Time", TIME, clock));
        }
        if weather {
            all.push(picture(HOURS, "Hours and days", WEATHER, hours));
        }
        all
    }

    /// What a picture is moved to: nothing while it shows now.
    fn moved_to(&self, id: FieldId) -> String {
        let shift = self.model.shift;
        let clock = self.model.this().and_then(|it| it.told.clock);
        let Some(clock) = clock else {
            return String::new();
        };
        let voice = self.voice();
        match (id, shift.day, shift.at) {
            (HOURS, Some(day), _) => voice.date(day),
            (_, _, Some(at)) => voice.when(when(clock, self.model.minute(), at)),
            _ => String::new(),
        }
    }

    fn settings(&mut self, view: &mut View) {
        let down = self.home() == DOWN;
        let off = self.why_for_long(Wish::Automatic);
        let place = self.model.place;
        let on = self.model.is_automatic() && !down;
        let here = self.model.here().map(|it| self.voice().name(it));
        let w = &mut self.words;
        let help = if down {
            w.label("Not known: the service does not answer")
        } else if on {
            w.label("Finds your place, and the clock follows")
        } else if place.paused || place.doubt.is_some() {
            w.label("Paused: on finds your place again")
        } else {
            w.sentence("Off: {} is set by hand", &[&here.unwrap_or_default()])
        };
        view.tabs = vec![
            tab(w, GENERAL, Chord::None, "General", None),
            tab(w, MESSAGES, Chord::F(1), "Messages", None),
        ];
        view.open_tab = Some(GENERAL);
        let mut auto = field(w, AUTO, "Automatic", Zone::Tab(GENERAL), switch(on)).off(off);
        auto.help = Some(help);
        auto.acts = true;
        view.fields = vec![auto];
    }

    fn ask_to_remove(&mut self, view: &mut View) {
        let city = self.asked.and_then(|id| self.model.city(id));
        let name = city.map(|it| self.voice().name(it)).unwrap_or_default();
        let back = Goto::State(self.home());
        let w = &mut self.words;
        let says = w.label("It leaves the list · found again by search");
        let yes = w.sentence("Remove {}", &[&name]);
        let place = Place::Question;
        view.commands.extend([
            command(w, NO, Chord::Esc, place, "Keep it").to(back),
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
        for mut turn in turns {
            for ask in std::mem::take(&mut turn.asks) {
                self.source.ask(self.ms, ask);
            }
            if let Some((text, tone, aloud)) = self.voice().turn(&turn) {
                self.note(&text, tone);
                let label = self.words.keep(text);
                said.extend(aloud.then_some(Act::Say(Said::Own(label), tone, None)));
            }
        }
        let mut acts = self.redrawn();
        acts.append(&mut said);
        acts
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
        let now = minute(self.source.utc(self.ms));
        let here = self.model.here().and_then(|it| it.told.clock);
        self.notes.push(Note {
            minute: time_of(local(now, here.map_or(0, |it| it.offset))),
            tone,
            text: text.into(),
        });
    }

    fn say(&mut self, text: String, tone: Tone) -> Act {
        self.note(&text, tone);
        Act::Say(Said::Own(self.words.keep(text)), tone, None)
    }

    /// What the engine must be told so that it shows the record as it is.
    fn redrawn(&mut self) -> Vec<Act> {
        let mut acts = Vec::new();
        let home = self.home();
        if self.model.chosen != self.chosen {
            self.pointed = None;
        }
        let gone = self.asked.is_some_and(|id| {
            let why = self.model.why(Wish::Remove(id));
            !matches!(why, None | Some(Why::Busy(_)))
        });
        let stays = match self.state {
            PREFS => true,
            NOTHING => home == MAIN,
            REMOVE => home == MAIN && !gone,
            _ => false,
        };
        let rows = self.make_rows();
        let shown = Self::shown(&rows);
        let changed = shown != self.rows;
        // Each found city has a button of its own on its row.
        let found = |rows: &Shown| rows.iter().filter(|it| it.1 == 1).copied().collect();
        let other: (Shown, Shown) = (found(&shown), found(&self.rows));
        if self.chosen != self.model.chosen
            && let Some(id) = self.model.chosen
        {
            acts.push(Act::Keep(RowId(id.0)));
        }
        if !stays && (self.state != home || self.chosen != self.model.chosen || other.0 != other.1)
        {
            // Not `Show`: that would take the marker out of the search.
            let focus = self.seen.get().focus;
            acts.push(Act::Go(Goto::State(home)));
            if focus == Some(Focus::Field)
                && self.open.is_none()
                && self.state == home
                && let Some(field) = self.field_here()
            {
                acts.push(Act::Edit(field, false));
            }
            return acts;
        }
        if changed && self.state != NOTHING {
            acts.push(Act::Rows(rows));
        }
        self.rows = shown;
        acts.push(Act::Homes(self.homes()));
        // First the values: what an open picture is drawn with must be no news to the
        // engine, or Escape would give it.
        acts.extend(self.truth());
        acts.push(Act::Follow(Box::new(self.see(self.state)), true));
        if self.state == NOTHING && changed {
            acts.push(Act::Again);
        }
        acts
    }

    /// The picture of the open tab, if it can be opened.
    fn field_here(&self) -> Option<FieldId> {
        self.why_not_move()
            .is_none()
            .then_some(match self.model.tab {
                Tab::Time => CLOCK,
                Tab::Weather => HOURS,
            })
    }

    /// The values that the record decides. The engine leaves the marked field as the
    /// hand has set it.
    fn truth(&self) -> Vec<Act> {
        if self.state == PREFS {
            let set = |doing| matches!(doing, Doing::Holding(_) | Doing::Finding);
            if self.model.errand.as_ref().is_some_and(|it| set(it.doing)) {
                return Vec::new();
            }
            let on = self.model.is_automatic() && self.home() != DOWN;
            return vec![Act::Put(AUTO, Value::Switch(on))];
        }
        if self.here(self.state).is_none() {
            return Vec::new();
        }
        self.put_time()
    }

    /// The engine learns what the pictures show.
    fn put_time(&self) -> Vec<Act> {
        let put = |id| Act::Put(id, Value::Own(letters(&self.moved_to(id))));
        vec![put(CLOCK), put(HOURS)]
    }

    /// Does what the owner wants, or says why not.
    pub(crate) fn wish(&mut self, wish: Wish) -> Vec<Act> {
        let was = self.model.errand.as_ref().map(|it| it.ask);
        let turn = self.model.wish(self.now(), wish);
        let mut acts = self.after(vec![turn]);
        let is = self.model.errand.as_ref().map(|it| it.ask);
        if is.is_some() && is != was {
            // Whatever was said last is over: the line says what is under way.
            acts.push(Act::Say(Said::Own(self.rest), Tone::Busy, Some(1)));
        }
        acts
    }

    /// The daemon has told something.
    pub(crate) fn hears(&mut self, news: &News) -> Vec<Act> {
        let turn = self.model.hear(self.now(), news);
        self.after(vec![turn])
    }

    /// The panel is opened: with where the owner is on top and chosen, and as a list.
    pub(crate) fn opens(&mut self) -> Vec<Act> {
        let turn = self.model.open(self.now());
        self.asked = None;
        let mut acts = self.after(vec![turn]);
        // The rows may have another order, which is only seen in a new drawing.
        let home = self.home();
        acts.extend([Act::Reset, Act::Show(home), Act::Fold(true)]);
        acts
    }

    /// Opens the picture of the open tab.
    fn take(&mut self) -> Vec<Act> {
        if let Some(why) = self.why_not_move() {
            return vec![self.say(why.text().to_string(), Tone::Why)];
        }
        let (tab, field) = match self.model.tab {
            Tab::Time => (TIME, CLOCK),
            Tab::Weather => (WEATHER, HOURS),
        };
        if self.open == Some(field) {
            return Vec::new();
        }
        vec![Act::Fold(false), Act::Tab(tab), Act::Edit(field, true)]
    }

    /// The large button, which is what Enter does in the list.
    fn go(&mut self, engine: &Engine) -> Vec<Act> {
        if self.home() == DOWN {
            return self.wish(Wish::Read);
        }
        let Some(city) = self.model.this() else {
            return self.wish(Wish::Save);
        };
        let found = !city.told.saved;
        let in_search = engine.focus() == Focus::Search;
        if !engine.page_seen() {
            let mut acts = vec![Act::Fold(false)];
            acts.extend(self.to_the_list(engine));
            return acts;
        }
        if found && in_search {
            // Else the letters of a name that is still being typed would save a place.
            return self.to_the_list(engine);
        }
        if found {
            self.wish(Wish::Save)
        } else {
            self.take()
        }
    }

    /// Moves the marker from the search to the list. The engine has no act for that;
    /// opening a tab puts the marker there if it is on a field.
    fn to_the_list(&self, engine: &Engine) -> Vec<Act> {
        if engine.focus() != Focus::Search {
            return Vec::new();
        }
        let tab = match self.model.tab {
            Tab::Time => TIME,
            Tab::Weather => WEATHER,
        };
        let field = engine.view().fields.first().map(|it| it.id);
        let field = field.map(|id| Act::Edit(id, false));
        field.into_iter().chain([Act::Tab(tab)]).collect()
    }

    /// The panel's part of a command.
    fn run(&mut self, id: CommandId, engine: &Engine) -> Vec<Act> {
        match id {
            AUTOMATIC => self.wish(Wish::Automatic),
            GO => self.go(engine),
            MOVE => self.take(),
            SAVE | SAVE_HINT => self.wish(Wish::Save),
            AGAIN => self.wish(Wish::Read),
            BACK_TO_NOW | NOW_HINT => {
                let mut acts = self.wish(Wish::Now);
                if self.open.is_some() {
                    // The picture shows now already: what is kept is just that.
                    acts.push(Act::Save);
                }
                acts
            }
            HERE => self.wish(Wish::Here),
            FIND => self.wish(Wish::Look),
            DROP => {
                self.asked = self.model.chosen;
                Vec::new()
            }
            YES => match self.asked.take() {
                Some(id) => self.wish(Wish::Remove(id)),
                None => Vec::new(),
            },
            NO => {
                self.asked = None;
                Vec::new()
            }
            CommandId(id) if id >= ADD => {
                self.model.choose(CityId(id - ADD));
                self.wish(Wish::Save)
            }
            _ => Vec::new(),
        }
    }

    fn saved(&mut self, id: FieldId, value: &Value) -> Vec<Act> {
        self.open = None;
        if id == AUTO {
            let on = self.model.is_automatic();
            return match value {
                Value::Switch(to) if *to != on => {
                    let refused = self.model.why(Wish::Automatic).is_some();
                    let mut acts = self.wish(Wish::Automatic);
                    if refused {
                        acts.push(Act::Put(AUTO, Value::Switch(on)));
                    }
                    acts
                }
                _ => self.truth(),
            };
        }
        if let Some(held) = self.held.take() {
            return self.let_go(held);
        }
        if let Some(bad) = self.model.typed.bad {
            // Enter and Tab keep a time, and these digits are none: they can be typed again.
            let why = self.voice().bad(bad);
            let says = self.say(why, Tone::Why);
            return vec![Act::Edit(id, true), says];
        }
        self.model.keep();
        self.redrawn()
    }

    /// The hand has let the picture go.
    fn let_go(&mut self, held: Held) -> Vec<Act> {
        if held.dead {
            self.model.give_back();
            return self.redrawn();
        }
        let hit = if held.moved { None } else { held.hit };
        let word = self.model.let_go(hit);
        if let (false, Some(city)) = (held.moved, held.city) {
            self.model.choose(city);
        }
        let mut acts = self.redrawn();
        if let Some(word) = word {
            let (text, tone) = self.voice().word(&word);
            acts.push(self.say(text, tone));
        }
        acts
    }

    /// The hand is on a picture.
    fn dragged(&mut self, id: FieldId, grip: Grip, first: bool) -> Vec<Act> {
        let at = self.memory.made((grip.point.x, grip.y));
        let Some(city) = self.model.this() else {
            return Vec::new();
        };
        let now = self.model.minute();
        if first {
            let hit = match id {
                HOURS => land::hit(&city.told, now, at),
                _ => None,
            };
            let on = match id {
                CLOCK => self.memory.city(at).map(CityId),
                _ => None,
            };
            let above = at.1 < LEADER && on.is_none();
            let dead = above || (id == HOURS && hit.is_none());
            self.held = Some(Held {
                dead,
                x: at.0,
                days: land::is_among_days(at.1),
                city: on,
                hit,
                moved: false,
            });
            if !dead {
                self.model.grab();
            }
            return Vec::new();
        }
        let Some(held) = &mut self.held else {
            return Vec::new();
        };
        if held.dead || (!held.moved && (at.0 - held.x).abs() < MOVED) {
            return Vec::new();
        }
        held.moved = true;
        let held = *held;
        let (over, left, right) = AWAY;
        let (x, y) = at;
        let away = y < -over || y > HEIGHT + over || x < -left || x > WIDTH + right;
        if away {
            self.model.drag_to(None);
        } else if id == CLOCK {
            let by = self.minutes(x - held.x);
            self.model.roll(by);
        } else {
            let place = land::along_only(at.0, held.days);
            let hit = land::hit(&city.told, now, place);
            if hit.is_some() {
                self.model.drag_to(hit);
            }
        }
        self.moved()
    }

    /// Another time is shown.
    fn moved(&mut self) -> Vec<Act> {
        self.redrawn()
    }

    /// The pointer is over a picture, or over none. Says whether that is seen.
    pub(crate) fn points(&mut self, over: Option<(FieldId, Over)>) -> bool {
        let was = (self.model.look, self.pointed);
        let at = over.map(|(id, grip)| (id, self.memory.made((grip.x, grip.y))));
        self.pointed = match at {
            Some((CLOCK, at)) if self.open.is_none() => self.memory.city(at).map(CityId),
            _ => None,
        };
        let hit = match (at, self.model.this()) {
            (Some((HOURS, at)), Some(city)) => land::hit(&city.told, self.model.minute(), at),
            _ => None,
        };
        self.model.point(hit);
        was != (self.model.look, self.pointed)
    }

    /// The search has changed.
    fn sifted(&mut self, engine: &Engine) -> Vec<Act> {
        if self.home() != MAIN {
            return Vec::new();
        }
        let typed = string(engine.search().0);
        self.model.search(&letters(typed.trim()));
        if engine.state() != NOTHING {
            let rows = engine.view().rows.iter().filter(|row| !row.hidden);
            let rows: Vec<_> = rows.map(|row| CityId(row.id.0)).collect();
            self.model.is_seen(&rows);
        }
        // Those of the engine are counted anew when it is drawn; till then this is it.
        self.redrawn()
    }
}

/// The key of a picture, if it is one.
fn move_key(key: Key, shift: bool) -> Option<MoveKey> {
    Some(match key {
        Key::Left => MoveKey::Along {
            on: false,
            far: shift,
        },
        Key::Right => MoveKey::Along {
            on: true,
            far: shift,
        },
        Key::Up => MoveKey::Up,
        Key::Down => MoveKey::Down,
        Key::Home => MoveKey::First,
        Key::End => MoveKey::Last,
        Key::Backspace => MoveKey::Back,
        Key::Char(letter) => match char::from_u32(letter)? {
            ':' => MoveKey::Colon,
            digit => MoveKey::Digit(digit.to_digit(10)?),
        },
        _ => return None,
    })
}

impl Host for TimeWeather {
    fn draw(&mut self, state: StateId) -> View {
        self.state = state;
        // What is open in the new drawing is told again.
        self.open = None;
        self.chosen = self.model.chosen;
        self.rows = Self::shown(&self.make_rows());
        self.see(state)
    }

    fn hear(&mut self, engine: &Engine, effect: &Effect) -> Vec<Act> {
        match effect {
            Effect::Row(RowId(id)) => {
                self.model.choose(CityId(*id));
            }
            Effect::Tab(tab @ (TIME | WEATHER)) => {
                self.model.open_tab(if *tab == TIME {
                    Tab::Time
                } else {
                    Tab::Weather
                });
                self.pointed = None;
                return self.redrawn();
            }
            Effect::Sifted(_) => return self.sifted(engine),
            // The settings were left another way than back: what waited behind them is over.
            Effect::IsShown { now, .. }
                if self.model.before.is_some()
                    && ![PREFS, REMOVE].contains(now)
                    && engine.edit().is_none() =>
            {
                (self.open, self.held) = (None, None);
                self.model.give_back();
                let mut acts = vec![Act::Forget];
                acts.extend(self.redrawn());
                return acts;
            }
            // Words that were typed while there were no rows are only told now.
            Effect::IsShown {
                now: MAIN | NOTHING,
                ..
            } => {
                let typed = string(engine.search().0);
                if letters(typed.trim()) != self.model.find.words {
                    return self.sifted(engine);
                }
            }
            Effect::Command { id, .. } => return self.run(*id, engine),
            Effect::LookAgain => {
                let mut acts = self.wish(Wish::Read);
                if self.model.reading.is_some() {
                    // Else the engine would say that all is up to date already.
                    acts.push(Act::Say(Said::Own(self.rest), Tone::Busy, Some(1)));
                }
                return acts;
            }
            Effect::Save(id, value) => return self.saved(*id, value),
            Effect::Editing(id) => {
                self.open = Some(*id);
                self.pointed = None;
                if *id != AUTO {
                    self.model.take();
                    return self.redrawn();
                }
            }
            Effect::Discarded(CLOCK | HOURS) => {
                self.open = None;
                self.held = None;
                self.model.give_back();
                if engine.selected() != self.model.chosen.map(|it| RowId(it.0)) {
                    // Another row was pressed: its own drawing comes next.
                    return Vec::new();
                }
                return self.redrawn();
            }
            Effect::Discarded(_) => self.open = None,
            Effect::DraftLost(CLOCK | HOURS) => {
                self.held = None;
                self.model.give_back();
            }
            Effect::OwnKey { key, shift, .. } => {
                if let Some(key) = move_key(*key, *shift) {
                    let word = self.model.move_key(key);
                    let mut acts = vec![Act::KeyUsed];
                    acts.extend(self.moved());
                    if let Some(word) = word {
                        let (text, tone) = self.voice().word(&word);
                        acts.push(self.say(text, tone));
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

impl TimeWeather {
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

    /// How many minutes the wave moves with the hand.
    fn minutes(&self, dx: f32) -> i64 {
        let all = self.model.cities.iter().map(|it| it.told.clock);
        let this = self.model.this().map(|it| it.told.clock);
        let all = all.chain(this).flatten().map(|it| it.offset);
        let reach = (all.clone().min().unwrap_or(0), all.max().unwrap_or(0));
        crate::wave::plan(reach).minutes(dx)
    }

    /// Moves the time to a minute of the day where the chosen city is. For the pictures.
    pub(crate) fn move_to(&mut self, time: u32) -> Vec<Act> {
        let digits = hour(time);
        for digit in digits.chars().filter_map(|it| it.to_digit(10)) {
            self.model.move_key(MoveKey::Digit(digit));
        }
        self.redrawn()
    }
}
