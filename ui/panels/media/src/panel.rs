//! The panel's part of the engine: what it hands over to be shown, and what it does
//! with what the engine tells. Everything it knows is in [`Model`]; how it looks is in
//! [`crate::face`].
//!
//! There is one way from a change to the screen. Whatever happens, by a key or by the
//! daemon, goes to the model, which gives back a [`Turn`]. [`Media::after`] sends what
//! is asked, and answers the engine with the acts that bring its drawing up to date.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use frame::parts::*;
use frame::words::{Instead, Words};
use kit::because;
use kit::picture::Picture;
use kit_core::core::engine::{Engine, Focus};
use kit_core::core::field::{Control, Field, Layout, Value, Zone};
use kit_core::core::find::Row;
use kit_core::core::ids::{CommandId, FieldId, Label, OptionId, RowId, StateId, TabId};
use kit_core::core::input::{Act, Effect, Grip, Key};
use kit_core::core::say::{Say, Tone};
use kit_core::core::view::{
    Bar, Chord, Homes, Look, Panel, Place, Role, SearchBox, Shape, StateFacts, View,
};
use kit_core::desk::Host;
use kit_core::desk::words::{Texts, letters, string};
use media_core::aim::AimKey;
use media_core::model::{Doing, Model, Player};
use media_core::news::Turn;
use media_core::seam::{Buttons, News, PlayerId};
use media_core::show::{Colour, Main, Stage, Why, Wish};

use crate::ids::*;
use crate::pretend::RULES;
use crate::said::{Voice, clock};
use crate::source::Source;

/// So many messages are kept.
const KEPT: usize = 100;
/// The three ways to set the bar's side buttons, in their order on the page.
pub const WAYS: [Buttons; 3] = [Buttons::Automatic, Buttons::Tracks, Buttons::Seconds];
/// The line of time in its field: how far it stands in at both ends and how far down.
const LINE: (i32, i32) = (16, 22);
/// The hand takes the line this near to it, and gives it back this far away.
const NEAR: i32 = 17;
const FAR: i32 = 70;

/// Something the panel has said.
pub struct Note {
    /// The minute of the day.
    pub minute: u32,
    pub tone: Tone,
    pub text: String,
}

/// What is seen of the panel, as far as its sentences depend on it.
#[derive(Clone, Copy, PartialEq, Default)]
pub struct Seen {
    /// Only the list.
    pub narrow: bool,
    /// The marker is on a field, so Enter is not the large button.
    pub apart: bool,
    /// The second tab is open.
    pub on_bar: bool,
}

/// The rows as the engine has them: who, whether it may be seen, under what heading.
type Shown = Vec<(u32, bool, u32)>;

/// The Media panel.
pub struct Media {
    pub(crate) model: Model,
    pub(crate) words: Words,
    pub(crate) notes: Vec<Note>,
    pub(crate) seen: Cell<Seen>,
    /// The words of the search, in small letters.
    pub(crate) query: String,
    source: Box<dyn Source>,
    pictures: RefCell<HashMap<String, Option<Picture>>>,
    /// The state that was drawn last.
    pub(crate) state: StateId,
    rows: Shown,
    chosen: Option<PlayerId>,
    /// The field that is being edited.
    open: Option<FieldId>,
    /// The engine has the line of time open, maybe behind the settings.
    aims: bool,
    /// What was seen when Alt T was pressed: Escape brings that back.
    from: Option<Seen>,
    /// The hand has the line.
    grabbed: bool,
    now: u64,
    /// Two labels for sentences that are made when they are drawn.
    rest: Label,
    place: Label,
}

impl Texts for Media {
    fn text(&self, label: Label) -> String {
        if label == self.rest {
            self.at_rest()
        } else if label == self.place {
            self.voice().place()
        } else {
            self.words.text(label)
        }
    }
    fn title(&self) -> String {
        self.words.say("Media")
    }
}

impl Media {
    /// The panel, which has heard nothing yet. `instead` has other words for its own.
    pub fn new(source: Box<dyn Source>, instead: Instead) -> Self {
        let mut words = Words::new(instead);
        let rest = words.keep("the sentence at rest".into());
        let place = words.keep("the help of the line of time".into());
        Self {
            model: Model::new(RULES, true),
            words,
            notes: Vec::new(),
            seen: Cell::new(Seen::default()),
            query: String::new(),
            source,
            pictures: RefCell::default(),
            state: NEW,
            rows: Vec::new(),
            chosen: None,
            open: None,
            aims: false,
            from: None,
            grabbed: false,
            now: 0,
            rest,
            place,
        }
    }

    /// The panel's fixed facts.
    pub fn facts() -> Panel {
        let states = [MAIN, EMPTY, HIDDEN, DOWN, NEW, NOTHING, PREFS];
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
            // The panel reads the players again by itself: nothing on it changes but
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

    /// The state that shows the record as it is.
    pub(crate) fn home(&self) -> StateId {
        match self.model.stage() {
            Stage::New => NEW,
            Stage::Down => DOWN,
            Stage::Empty => EMPTY,
            Stage::Hidden(_) => HIDDEN,
            Stage::Players => MAIN,
        }
    }

    /// The player that a page is about, if there is one.
    pub(crate) fn here(&self, state: StateId) -> Option<&Player> {
        match state {
            NOTHING => None,
            _ if self.home() == MAIN => self.model.here(),
            _ => None,
        }
    }

    /// The picture of what a player plays.
    pub(crate) fn picture(&self, player: &Player) -> Option<Picture> {
        if player.art.is_empty() {
            return None;
        }
        let name = string(&player.art);
        let mut all = self.pictures.borrow_mut();
        if !all.contains_key(&name) {
            // Only what is there now is worth keeping.
            all.retain(|known, _| {
                let mut players = self.model.players.iter();
                players.any(|it| string(&it.art) == *known)
            });
        }
        let read = || self.source.picture(&name);
        all.entry(name.clone()).or_insert_with(read).clone()
    }

    /// The sentence while there is nothing else to say.
    fn at_rest(&self) -> String {
        let seen = self.seen.get();
        let bottom = self.model.bottom(seen.narrow, seen.apart);
        let plain = matches!(bottom.say, media_core::show::Say::Rest(_));
        if plain && self.state == NOTHING {
            return self.words.say("Nothing found");
        }
        if plain && self.home() == NEW {
            return self.words.say("Looking for media players");
        }
        if plain && let Some(found) = self.found() {
            return found;
        }
        self.voice().bottom(bottom.say)
    }

    /// Why the search has found the chosen player, if its title does not show it.
    fn found(&self) -> Option<String> {
        let player = self.model.here()?;
        let voice = self.voice();
        if self.query.is_empty() || voice.name(player).to_lowercase().contains(&self.query) {
            return None;
        }
        let by = string(&player.artist);
        let has_bar = self.model.has_bar(player.id);
        let mut told = vec![voice.service(player), by.clone(), string(&player.album)];
        told.extend([voice.kind(player), voice.stand(player)]);
        told.extend(has_bar.then(|| self.words.say("Has the bar")));
        let begins = |it: &&String| {
            let folded = format!(" {}", it.to_lowercase());
            folded.contains(&format!(" {}", self.query))
        };
        let hit = told.iter().find(begins)?;
        Some(if *hit == by || by.is_empty() {
            hit.clone()
        } else {
            format!("{hit} · {by}")
        })
    }

    // ---- What the engine is told ----

    fn row_of(&self, player: &Player) -> Row {
        let folded = |text: &str| frame::text::folded_letters(text);
        let voice = self.voice();
        let has_bar = self.model.has_bar(player.id);
        let kept = self.model.is_kept(player.id);
        let said = |is: bool, text: &str| {
            if is {
                self.words.say(text)
            } else {
                String::new()
            }
        };
        let words = [
            voice.service(player),
            string(&player.artist),
            string(&player.album),
            voice.kind(player),
            voice.stand(player),
            said(has_bar, "bar"),
            said(kept, "kept"),
        ];
        let words = words.join(" ");
        let name = voice.name(player);
        Row {
            id: RowId(player.id.0),
            name: folded(&name),
            text: folded(&name),
            words: words.split_whitespace().map(folded).collect(),
            kinds: Vec::new(),
            away: false,
            helper: false,
            allowed: self.model.is_shown(player),
            leads_to: Some(MAIN),
            enter: None,
            heading: u32::from(self.model.is_short(player)),
            place: 0,
            hidden: false,
        }
    }

    /// The rows there are, those that nothing finds included. None while the list has
    /// something else in their place.
    fn make_rows(&self) -> Vec<Row> {
        if !matches!(self.home(), MAIN | HIDDEN) {
            return Vec::new();
        }
        let mut rows: Vec<_> = self
            .model
            .players
            .iter()
            .map(|it| self.row_of(it))
            .collect();
        rows.sort_by_key(|row| row.heading);
        rows
    }

    fn shown(rows: &[Row]) -> Shown {
        let row = |row: &Row| (row.id.0, row.allowed, row.heading);
        rows.iter().map(row).collect()
    }

    /// Why the core says no, for a label.
    fn why(&mut self, wish: Wish) -> Option<Label> {
        let why = self.model.why(wish)?;
        let why = self.voice().why(why);
        Some(self.words.keep_reason(why))
    }

    /// The same, but not because something else is under way: that passes, and a
    /// switch that dims for half a second only flickers. A press says why.
    fn why_for_long(&mut self, wish: Wish) -> Option<Label> {
        match self.model.why(wish) {
            Some(Why::Busy(_)) => None,
            _ => self.why(wish),
        }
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
        view
    }

    fn homes(&self) -> Homes {
        Homes {
            after_settings: Some(self.home()),
            after_nothing: Some(self.home()),
        }
    }

    fn bar(&self) -> Bar {
        let bottom = self.model.bottom(false, false);
        let busy = bottom.colour == Colour::Busy;
        Bar {
            says: self.rest,
            at_rest: true,
            tone: match bottom.colour {
                Colour::Plain => Tone::Plain,
                Colour::Busy => Tone::Busy,
                Colour::Warn => Tone::Warn,
                Colour::Bad => Tone::Err,
            },
            holds: busy || bottom.check,
            runs: busy,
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
        let why = self.why_for_long(Wish::FollowOrNot);
        let bar = self.model.bar.and_then(|id| self.model.player(id));
        let bar = bar.map(|it| self.voice().name(it));
        let stop = self.voice().stop(self.model.stoppable().len());
        let kept = self.model.kept.is_some();
        let w = &mut self.words;
        let follow = match bar {
            _ if kept => w.label("Let the bar follow what plays"),
            Some(name) => w.sentence("Keep {} on the bar", &[&name]),
            None => w.label("Keep one player on the bar"),
        };
        let stop = w.keep(stop);
        view.commands.extend([
            command(w, LOOK, Chord::F(5), Place::Top, "Read the players again").role(Role::Look),
            named(FOLLOW, alt('a'), Place::Top, follow).asleep(why),
            command(w, GEAR, Chord::AltEnter, Place::Top, "Media settings").role(Role::Settings),
            // Never asleep: pressed at the wrong time they say why.
            command(w, CHECK, alt('k'), Place::Bar, "check"),
            named(STOP, alt('x'), Place::Bar, stop),
        ]);
    }

    /// The page, or what stands in its place.
    fn page(&mut self, bare: bool, nothing: bool, view: &mut View) {
        let none = nothing.then(|| self.words.why(because!("Nothing is selected")));
        let why = |it: &mut Self, wish| none.or_else(|| it.why(wish));
        let main = self.main_name();
        let page = Place::Page;
        let play = why(self, Wish::PlayOrPause);
        let player = self.model.here().filter(|_| !bare);
        let app = player.map(|it| string(&it.app));
        let app = app.unwrap_or_else(|| self.words.say("the player"));
        let window = player.map(|it| if it.via.is_empty() { &it.app } else { &it.via });
        let window = window.map_or_else(|| app.clone(), |it| string(it));
        let play = named(PLAY, alt('p'), page, main).asleep(play);
        if bare {
            let other = match self.model.main() {
                _ if nothing => command(
                    &mut self.words,
                    CLEAR,
                    Chord::None,
                    page,
                    "Clear the search",
                )
                .role(Role::ClearSearch)
                .on_esc(),
                Main::Settings => {
                    let name = "Open the settings: they hide short sounds";
                    command(&mut self.words, OPTIONS, Chord::None, page, name).role(Role::Settings)
                }
                Main::AskAgain => {
                    let name = "Ask the media service again";
                    command(&mut self.words, AGAIN, Chord::None, page, name)
                }
                _ => {
                    let name = "Look for players again";
                    command(&mut self.words, AGAIN, Chord::None, page, name)
                }
            };
            view.commands.extend([other.main(), play]);
        } else {
            view.commands.push(play.main());
        }
        let seats = [
            (PREVIOUS, 'b', Wish::Previous, "Previous in {}", &app),
            (BACK, 'r', Wish::Hop(-30), "Back 30 seconds", &app),
            (ON, 'f', Wish::Hop(30), "Forward 30 seconds", &app),
            (NEXT, 'n', Wish::Next, "Next in {}", &app),
            (WINDOW, 'o', Wish::Raise, "Show {}", &window),
        ];
        for (id, key, wish, name, of) in seats {
            let why = why(self, wish);
            let name = self.words.sentence(name, &[of]);
            let mut seat = named(id, alt(key), page, name).asleep(why);
            seat.direct = id == WINDOW;
            view.commands.push(seat);
        }
        self.keys_of_the_tabs(none, view);

        let asleep = none.or_else(|| match (bare, self.why(Wish::PlayOrPause)) {
            (true, None) => Some(self.words.why(because!("No player is open"))),
            (true, why) => why,
            _ => None,
        });
        let w = &mut self.words;
        view.tabs = vec![
            tab(w, PLAYER, Chord::None, "Player", None),
            tab(w, ON_BAR, Chord::F(7), "In the bar", asleep),
        ];
        view.open_tab = Some(PLAYER);
        if !bare {
            view.fields = self.fields();
        }
    }

    /// Commands that stand on one tab and whose keys work on both, and in the narrow
    /// list.
    fn keys_of_the_tabs(&mut self, none: Option<Label>, view: &mut View) {
        let aim = match self.model.aim {
            Some(aim) => {
                let to = clock(aim.to);
                (self.words.sentence("Go to {}", &[&to]), None)
            }
            None => (
                self.words.label("Choose another place"),
                none.or_else(|| self.why(Wish::Aim)),
            ),
        };
        let keep = none.or_else(|| self.why_for_long(Wish::KeepHere));
        let sound = none.or_else(|| self.why(Wish::Audio));
        let kept = self.model.chosen.is_some_and(|id| self.model.is_kept(id));
        let name = self.model.here().map(|it| self.voice().name(it));
        let name = name.unwrap_or_default();
        let w = &mut self.words;
        let hold = if kept {
            w.label("Let the bar follow what plays")
        } else {
            w.sentence("Keep {} on the bar", &[&name])
        };
        let page = Place::Page;
        let mut all = [
            named(AIM, alt('t'), page, aim.0).asleep(aim.1),
            command(w, AUDIO, alt('e'), page, "Open in Audio").asleep(sound),
            named(KEEP_IT, alt('i'), page, hold).asleep(keep),
        ];
        for command in &mut all {
            command.direct = true;
        }
        view.commands.extend(all);
    }

    /// What the large button does.
    fn main_name(&mut self) -> Label {
        let name = self.model.here().map(|it| self.voice().name(it));
        let name = name.unwrap_or_default();
        let sentence = match self.model.main() {
            Main::Pause | Main::PauseAgain => "Pause {}",
            Main::PlayAgain => "Play {} again",
            _ => "Play {}",
        };
        self.words.sentence(sentence, &[&name])
    }

    /// Who has the bar, in the words of the switch beside it.
    fn bar_is(&self, player: &Player) -> String {
        let voice = self.voice();
        let has = self.model.bar.and_then(|id| self.model.player(id));
        match has {
            _ if self.model.is_kept(player.id) => {
                self.words.say("On · off: the bar follows what plays")
            }
            None => self.words.say("Nobody has it · on keeps it here"),
            Some(has) if has.id == player.id => {
                self.words.say("Has the bar now · on keeps it here")
            }
            Some(has) => {
                let sentence = if self.model.kept.is_some() {
                    "Keeps it: {} · on keeps it here"
                } else {
                    "Has it: {} · on keeps it here"
                };
                self.words.fill(sentence, &[&voice.name(has)])
            }
        }
    }

    /// The fields of both tabs. None is saved by the engine: the daemon tells what
    /// holds, and until then the old value does.
    fn fields(&mut self) -> Vec<Field> {
        let Some(player) = self.model.here() else {
            return Vec::new();
        };
        let kept = self.model.is_kept(player.id);
        let way = way_of(player.buttons);
        let help = self.bar_is(player);
        let help = self.words.keep(help);
        let line = self.place_value();
        let no_place = match self.model.aim {
            Some(_) => None,
            None => self.why(Wish::Aim),
        };
        let no_bar = self.why_for_long(Wish::KeepHere);
        let place = self.place;
        let w = &mut self.words;
        let goes = w.label("go");
        let line = Control::Own {
            value: letters(&line),
            editing: 0,
            up_down: true,
            left_right: true,
            said: None,
        };
        let mut line = field(w, PLACE, "Place", Zone::Tab(PLAYER), line).off(no_place);
        line.help = no_place.is_none().then_some(place);
        line.does = Some(goes);
        let mut keep = field(w, KEEP, "Keep on bar", Zone::Tab(ON_BAR), switch(kept)).off(no_bar);
        keep.help = Some(help);
        let ways = pick(w, &["Automatic", "Tracks", "30 s"], way, Layout::Line);
        let ways = field(w, BUTTONS, "Buttons", Zone::Tab(ON_BAR), ways)
            .help(w, "Buttons on the bar")
            .off(no_bar);
        let mut all = vec![line, keep, ways];
        for field in &mut all {
            field.acts = true;
            field.tab_keeps = true;
        }
        all
    }

    /// The place that is being chosen, once it was moved: only then would something be
    /// lost.
    fn place_value(&self) -> String {
        match self.model.aim {
            Some(aim) if aim.moved => clock(aim.to),
            _ => String::new(),
        }
    }

    fn settings(&mut self, view: &mut View) {
        let down = self.home() == DOWN;
        let rules = self.model.rules;
        let keeper = self.model.kept.and_then(|id| self.model.player(id));
        let keeper = keeper.map(|it| self.voice().name(it));
        let no_bar = self.why_for_long(Wish::FollowOrNot);
        let no = down.then(|| {
            self.words
                .why(because!("The media service does not answer"))
        });
        let shows = self.model.show_short;
        let w = &mut self.words;
        view.tabs = vec![
            tab(w, GENERAL, Chord::None, "General", None),
            tab(w, MESSAGES, Chord::F(1), "Messages", None),
        ];
        view.open_tab = Some(GENERAL);
        let zone = Zone::Tab(GENERAL);
        let follows = match &keeper {
            Some(name) => w.sentence("Off · {} keeps the bar", &[name]),
            None => w.label("On · what started last has the bar"),
        };
        let on = keeper.is_none() && !down;
        let mut follow = field(w, FOLLOWS, "Bar follows what plays", zone, switch(on)).off(no_bar);
        follow.help = Some(follows);
        let takes = if rules.short_on_bar {
            "On · a message can take the keys"
        } else {
            "Off · bar and media keys stay"
        };
        let short = i64::from(rules.short_s);
        let takes_bar = switch(rules.short_on_bar && !down);
        view.fields = vec![
            follow,
            field(w, SHORT_BAR, "Short sounds take the bar", zone, takes_bar)
                .help(w, takes)
                .off(no),
            field(w, SHOW_SHORT, "Show short sounds", zone, switch(shows))
                .help(w, "A search always finds them"),
            field(w, SHORT, "Short is up to", zone, number(short, 1, 60, 1))
                .unit(w, " s")
                .help(w, "Only sounds of unknown kind")
                .rule(w, "Takes 1 to 60 seconds")
                .off(no),
        ];
        for field in &mut view.fields {
            field.acts = true;
            field.tab_keeps = true;
        }
    }

    // ---- What happens ----

    /// Everything goes this way: sends what is asked, brings the engine's drawing up
    /// to the record, and says what there is to say.
    fn after(&mut self, turns: Vec<Turn>) -> Vec<Act> {
        let mut said = Vec::new();
        for mut turn in turns {
            for ask in std::mem::take(&mut turn.asks) {
                self.source.ask(self.now, ask);
            }
            if let Some((text, tone, aloud)) = self.voice().turn(&turn) {
                self.note(&text, tone);
                let label = self.words.keep(text);
                said.extend(aloud.then_some(Act::Say(Say::Own(label), tone, None)));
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
        self.notes.push(Note {
            minute: self.source.minute(self.now),
            tone,
            text: text.into(),
        });
    }

    /// What the engine must be told so that it shows the record as it is.
    fn redrawn(&mut self) -> Vec<Act> {
        let mut acts = Vec::new();
        if self.aims && self.model.aim.is_none() {
            // Another piece has begun. The line is let go, here or behind the settings.
            self.aims = false;
            acts.push(if self.open == Some(PLACE) {
                Act::Tab(PLAYER)
            } else {
                Act::Forget
            });
        }
        let home = self.home();
        let stays = self.state == PREFS || (self.state == NOTHING && home == MAIN);
        let rows = self.make_rows();
        let shown = Self::shown(&rows);
        let changed = shown != self.rows;
        if self.chosen != self.model.chosen
            && let Some(id) = self.model.chosen
        {
            // Else the engine would go on showing the row that was chosen before, also
            // when the settings hide it now.
            acts.push(Act::Keep(RowId(id.0)));
        }
        if !stays {
            if self.state != home || self.chosen != self.model.chosen {
                acts.push(Act::Show(home));
                return acts;
            }
            if changed && matches!(home, MAIN | HIDDEN) {
                acts.push(Act::Rows(rows));
            }
        } else if self.state == PREFS && changed {
            acts.push(Act::Rows(rows));
        }
        self.rows = shown;
        acts.push(Act::Homes(self.homes()));
        acts.push(Act::Follow(Box::new(self.see(self.state)), true));
        if self.state == NOTHING && changed {
            acts.push(Act::Again);
        }
        acts.extend(self.truth());
        acts
    }

    /// The values that the daemon decides. The engine leaves the marked field as the
    /// hand has set it; once nothing is under way, what holds is put there.
    fn truth(&self) -> Vec<Act> {
        let set = |it: &media_core::model::Errand| {
            matches!(
                it.doing,
                Doing::Keeping | Doing::Following | Doing::Setting(_) | Doing::Ruling(_)
            )
        };
        if self.model.errand.as_ref().is_some_and(set) {
            return Vec::new();
        }
        let all = [KEEP, BUTTONS, FOLLOWS, SHORT_BAR, SHOW_SHORT, SHORT];
        let all = all.into_iter().filter(|id| self.open != Some(*id));
        all.filter_map(|id| Some(Act::Put(id, self.value(id)?)))
            .collect()
    }

    /// What a field holds as far as is known.
    fn value(&self, id: FieldId) -> Option<Value> {
        let here = self.model.here();
        let rules = self.model.rules;
        let known = self.home() != DOWN;
        Some(match id {
            KEEP => Value::Switch(self.model.is_kept(here?.id)),
            BUTTONS => Value::Pick(Some(OptionId(way_of(here?.buttons)))),
            FOLLOWS => Value::Switch(self.model.kept.is_none() && known),
            SHORT_BAR => Value::Switch(rules.short_on_bar && known),
            SHOW_SHORT => Value::Switch(self.model.show_short),
            SHORT => Value::Number(Some(rules.short_s.into())),
            _ => return None,
        })
    }

    /// Does what the owner wants, or says why not.
    pub(crate) fn wish(&mut self, wish: Wish) -> Vec<Act> {
        let turn = self.model.wish(self.now, wish);
        self.after(vec![turn])
    }

    /// The daemon has told something.
    pub(crate) fn hears(&mut self, news: &News) -> Vec<Act> {
        let turn = self.model.hear(self.now, news);
        self.after(vec![turn])
    }

    /// The panel is opened: a new order, and as a list.
    pub(crate) fn opens(&mut self) -> Vec<Act> {
        let turn = self.model.open(self.now);
        self.query.clear();
        let mut acts = self.after(vec![turn]);
        // The rows may have another order, which is only seen in a new drawing.
        let home = self.home();
        acts.extend([Act::Reset, Act::Show(home), Act::Fold(true)]);
        acts
    }

    /// The panel's part of a command.
    fn run(&mut self, id: CommandId, tab: Option<TabId>) -> Vec<Act> {
        let name = |player: &Player, via: bool| match via && !player.via.is_empty() {
            true => string(&player.via),
            false => string(&player.app),
        };
        let wish = match id {
            FOLLOW => Wish::FollowOrNot,
            PLAY => Wish::PlayOrPause,
            PREVIOUS => Wish::Previous,
            BACK => Wish::Hop(-30),
            ON => Wish::Hop(30),
            NEXT => Wish::Next,
            AGAIN => Wish::Read,
            STOP => Wish::PauseAll,
            CHECK => Wish::Check,
            WINDOW | AUDIO => {
                let of = self.model.here().map(|it| name(it, id == WINDOW));
                let sentence = if id == WINDOW {
                    "{} comes to the front"
                } else {
                    "Audio opens at {}"
                };
                let says = self.words.fill(sentence, &[&of.unwrap_or_default()]);
                let mut acts = self.wish(if id == WINDOW {
                    Wish::Raise
                } else {
                    Wish::Audio
                });
                self.note(&says, Tone::Plain);
                let says = self.words.keep(says);
                acts.push(Act::Say(Say::Own(says), Tone::Plain, None));
                return acts;
            }
            KEEP_IT if self.seen.get().narrow => {
                // The first press shows what the second one changes.
                let kept = self
                    .model
                    .here()
                    .is_some_and(|it| self.model.is_kept(it.id));
                let title = self.model.here().map(|it| self.voice().name(it));
                let says = if kept {
                    self.words.label("Let the bar follow what plays: Alt I")
                } else {
                    let title = title.unwrap_or_default();
                    self.words.sentence("Keep {} on the bar: Alt I", &[&title])
                };
                return vec![
                    Act::Fold(false),
                    Act::Tab(ON_BAR),
                    Act::Say(Say::Own(says), Tone::Why, None),
                ];
            }
            KEEP_IT => Wish::KeepHere,
            // Enter would do the same: the line is saved, which goes there.
            AIM if self.open == Some(PLACE) => return vec![Act::Save],
            AIM => {
                self.from = Some(Seen {
                    on_bar: tab == Some(ON_BAR),
                    ..self.seen.get()
                });
                return vec![Act::Fold(false), Act::Tab(PLAYER), Act::Edit(PLACE, true)];
            }
            _ => return Vec::new(),
        };
        let mut acts = self.wish(wish);
        if self.open == Some(PLACE) {
            // Before the drawing, which must be no news to the engine, or Escape would
            // give it.
            acts.insert(0, self.put_place());
        }
        acts
    }

    /// The engine learns where the mark is now.
    fn put_place(&self) -> Act {
        Act::Put(PLACE, Value::Own(letters(&self.place_value())))
    }

    fn aimed(&mut self) -> Vec<Act> {
        let mut acts = vec![self.put_place()];
        acts.extend(self.redrawn());
        acts
    }

    /// Back to what was seen before Alt T.
    fn go_back(&mut self, sent: bool) -> Vec<Act> {
        let Some(from) = self.from.take() else {
            return Vec::new();
        };
        let mut acts = vec![];
        if !from.apart {
            // The engine has no act for the list; opening a tab puts the marker there.
            // What was sent is seen arriving on the first tab.
            let back = from.on_bar && !sent;
            acts.push(Act::Tab(if back { ON_BAR } else { PLAYER }));
        }
        if from.narrow {
            acts.push(Act::Fold(true));
        }
        acts
    }

    /// What may not be asked for now stays in the hand, and the line says why: the field is
    /// opened again before the save is answered.
    fn stays_open(&mut self, id: FieldId, wish: Wish) -> Option<Vec<Act>> {
        self.model.why(wish)?;
        let mut acts = vec![Act::Edit(id, true)];
        acts.extend(self.wish(wish));
        Some(acts)
    }

    fn saved(&mut self, id: FieldId, value: &Value) -> Vec<Act> {
        self.open = None;
        let here = |it: &Self| it.model.here().is_some_and(|p| it.model.is_kept(p.id));
        let wish = match (id, value) {
            (PLACE, _) => {
                if let Some(acts) = self.stays_open(id, Wish::Jump) {
                    return acts;
                }
                self.aims = false;
                let mut acts = self.go_back(true);
                acts.extend(self.wish(Wish::Jump));
                return acts;
            }
            (KEEP, Value::Switch(on)) if *on != here(self) => Wish::KeepHere,
            (FOLLOWS, Value::Switch(on)) if *on == self.model.kept.is_some() => Wish::FollowOrNot,
            (BUTTONS, Value::Pick(Some(way))) => match WAYS.get(way.0 as usize) {
                Some(way) => Wish::Buttons(*way),
                None => return Vec::new(),
            },
            (SHORT_BAR, Value::Switch(on)) => Wish::ShortOnBar(*on),
            (SHOW_SHORT, Value::Switch(on)) => Wish::ShowShort(*on),
            (SHORT, Value::Number(Some(up_to))) => {
                Wish::ShortUpTo(u32::try_from(*up_to).unwrap_or(0))
            }
            _ => return self.truth(),
        };
        if [BUTTONS, SHORT].contains(&id) {
            if self.value(id).as_ref() == Some(value) {
                return Vec::new();
            }
            if let Some(acts) = self.stays_open(id, wish) {
                return acts;
            }
        }
        let refused = self.model.why(wish).is_some();
        let mut acts = self.wish(wish);
        if refused && let Some(value) = self.value(id) {
            acts.push(Act::Put(id, value));
        }
        acts
    }

    /// The hand is on the line of time.
    fn dragged(&mut self, grip: Grip, first: bool) -> Vec<Act> {
        let (x, y) = (grip.point.x, grip.y);
        let (inset, middle) = LINE;
        let (from, to) = (inset, grip.point.width as i32 - inset);
        let away = (y - middle).abs();
        let mut acts = Vec::new();
        if first {
            // Letting go leaves the mark where it is: only Enter and Tab go there.
            acts.push(Act::Stay);
            self.grabbed = away <= NEAR && x >= from - 12 && x <= to + 12;
            if !self.grabbed {
                if self.model.aim.is_some_and(|aim| !aim.moved) {
                    acts.push(Act::Tab(PLAYER));
                }
                return acts;
            }
        }
        if self.grabbed {
            self.model.aim_hand(first, away > FAR, x, from, to);
            acts.extend(self.aimed());
        }
        acts
    }

    /// The search has changed.
    fn sifted(&mut self, engine: &Engine, found: usize) -> Vec<Act> {
        self.query = string(engine.search().0).trim().to_lowercase();
        let searching = !self.query.is_empty();
        if searching == self.model.searching {
            return Vec::new();
        }
        self.model.search(searching);
        // The search finds short sounds that the settings hide.
        if self.model.show_short {
            return Vec::new();
        }
        if found == 0 && searching {
            return vec![Act::Again];
        }
        let rows = self.make_rows();
        self.rows = Self::shown(&rows);
        vec![Act::Rows(rows)]
    }
}

/// The key of the line of time, if it is one.
fn aim_key(key: Key, shift: bool) -> Option<AimKey> {
    let far = if shift { 30 } else { 5 };
    Some(match key {
        Key::Left => AimKey::By(-far),
        Key::Right => AimKey::By(far),
        Key::Up => AimKey::Mark(true),
        Key::Down => AimKey::Mark(false),
        Key::Home => AimKey::Start,
        Key::End => AimKey::End,
        Key::Backspace => AimKey::Back,
        Key::Char(letter) => AimKey::Digit(char::from_u32(letter)?.to_digit(10)?),
        _ => return None,
    })
}

/// The place of a way in [`WAYS`].
fn way_of(buttons: Buttons) -> u32 {
    WAYS.iter().position(|it| *it == buttons).unwrap_or(0) as u32
}

impl Host for Media {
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
                self.model.choose(PlayerId(*id));
                self.from = None;
                if self.aims {
                    // It waited behind the settings, and the same row was pressed.
                    self.aims = false;
                    self.model.drop_aim();
                }
            }
            // The settings were left for the search: what waited behind them is over.
            Effect::IsShown { now, .. }
                if self.aims && *now != PREFS && engine.edit().is_none() =>
            {
                self.aims = false;
                self.from = None;
                self.model.drop_aim();
                let mut acts = vec![Act::Forget];
                acts.extend(self.redrawn());
                return acts;
            }
            // Words that were typed while there were no rows are only told now.
            Effect::IsShown { now: MAIN, .. } => {
                let shown = engine.view().rows.iter().filter(|row| !row.hidden);
                return self.sifted(engine, shown.count());
            }
            Effect::Command { id, .. } => return self.run(*id, engine.view().open_tab),
            Effect::LookAgain => {
                let mut acts = self.wish(Wish::Read);
                if self.model.reading.is_some() {
                    // Else the engine would say that all is up to date already.
                    acts.push(Act::Say(Say::Own(self.rest), Tone::Busy, Some(1)));
                }
                return acts;
            }
            Effect::Save(id, value) => return self.saved(*id, value),
            Effect::Editing(id) => {
                self.open = Some(*id);
                if *id == PLACE {
                    self.aims = true;
                    self.model.take_aim();
                    return self.redrawn();
                }
            }
            Effect::Discarded(id) => {
                self.open = None;
                if *id == PLACE {
                    self.aims = false;
                    self.model.drop_aim();
                    if engine.selected() != self.model.chosen.map(|it| RowId(it.0)) {
                        // Another row was pressed: its own drawing comes next.
                        self.from = None;
                        return Vec::new();
                    }
                    // Only Escape leaves the marker on the line.
                    let mut acts = if engine.focus() == Focus::Field {
                        self.go_back(false)
                    } else {
                        self.from = None;
                        Vec::new()
                    };
                    acts.extend(self.redrawn());
                    return acts;
                }
            }
            Effect::DraftLost(PLACE) => {
                self.aims = false;
                self.model.drop_aim();
            }
            Effect::OwnKey { key, shift, .. } => {
                if let Some(key) = aim_key(*key, *shift) {
                    self.model.aim_key(key);
                    let mut acts = vec![Act::KeyUsed];
                    acts.extend(self.aimed());
                    return acts;
                }
            }
            Effect::Dragged { grip, first, .. } => return self.dragged(*grip, *first),
            Effect::Sifted(found) => return self.sifted(engine, *found),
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

impl Media {
    /// Notes the time.
    pub(crate) fn at(&mut self, now: u64) {
        self.now = self.now.max(now);
    }

    /// When something is due, in the model or in the source.
    pub(crate) fn due(&self) -> Option<u64> {
        let all = [self.model.due(), self.source.due()];
        all.into_iter().flatten().min()
    }

    /// Time has passed.
    pub(crate) fn passes(&mut self, now: u64) -> Vec<Act> {
        self.at(now);
        let news = self.source.pass(now);
        let mut turns: Vec<_> = news.iter().map(|it| self.model.hear(now, it)).collect();
        turns.push(self.model.pass(now));
        self.after(turns)
    }

    /// Moves the mark to a second. For the pictures.
    pub(crate) fn aim_at(&mut self, second: u64) -> Vec<Act> {
        let from = self.model.aim.map_or(0, |aim| aim.to);
        let by = second as i64 - from as i64;
        self.model.aim_key(AimKey::By(by));
        self.aimed()
    }
}
