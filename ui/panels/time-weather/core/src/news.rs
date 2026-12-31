//! What happens to the record when something is told, or when time passes.

use crate::find::{copy_told, holds_place};
use crate::model::{City, Doing, Model, Place, READ_MS, SHOW_MS, Service, is, place_in};
use crate::seam::{Ask, CityId, News, Now, Reply, Told, Whereabouts};
use crate::show::Word;
use crate::text::{Text, copy, same};

/// What follows from something that happened.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Turn {
    /// What is asked of the daemon.
    pub asks: Vec<Ask>,
    /// What there is to say.
    pub says: Option<Word>,
}

impl Turn {
    /// Nothing follows.
    pub fn nothing() -> Turn {
        Turn {
            asks: Vec::new(),
            says: None,
        }
    }

    /// Says this instead of what was to be said before.
    pub(crate) fn say(&mut self, word: Word) {
        self.says = Some(word);
    }
}

/// The place in a list that has this key.
fn with_key(list: &[City], key: &Text) -> Option<CityId> {
    let mut i = 0;
    while i < list.len() {
        if let Some(city) = list.get(i) {
            if same(&city.told.key, key) {
                return Some(city.id);
            }
        }
        i = i.saturating_add(1);
    }
    None
}

/// Is there a place with this key among those that were told?
fn tells_key(told: &[Told], key: &Text) -> bool {
    let mut i = 0;
    while i < told.len() {
        if let Some(one) = told.get(i) {
            if same(&one.key, key) {
                return true;
            }
        }
        i = i.saturating_add(1);
    }
    false
}

/// The place in a list that is the same place on earth. `but` leaves out those whose key
/// was told: they are somebody already.
fn with_place(list: &[City], place: &Text, but: &[Told]) -> Option<CityId> {
    if place.is_empty() {
        return None;
    }
    let mut i = 0;
    while i < list.len() {
        if let Some(city) = list.get(i) {
            if same(&city.told.place, place) && !tells_key(but, &city.told.key) {
                return Some(city.id);
            }
        }
        i = i.saturating_add(1);
    }
    None
}

impl Model {
    /// Time has passed.
    pub fn pass(&mut self, now: Now) -> Turn {
        let mut turn = Turn::nothing();
        let ms = if now.ms > self.now.ms {
            now.ms
        } else {
            self.now.ms
        };
        self.now = Now { ms, utc: now.utc };
        self.settle();
        let mut late = false;
        if let Some(errand) = &self.errand {
            late = self.now.ms >= errand.until;
        }
        if late {
            self.end_errand(false, &mut turn);
        }
        if let Some(reading) = self.reading {
            if self.now.ms >= reading.until {
                self.reading = None;
                turn.say(Word::NotRead);
            }
        }
        if !self.is_down() {
            self.pass_find(&mut turn);
        }
        turn
    }

    /// The daemon has told something.
    pub fn hear(&mut self, now: Now, news: &News) -> Turn {
        let mut turn = self.pass(now);
        match news {
            News::Told { cities, place } => self.hear_told(cities, place, &mut turn),
            News::Down => {
                if self.is_down() {
                    return turn;
                }
                self.service = Service::Down;
                self.errand = None;
                self.reading = None;
                self.find.ask = None;
                self.before = None;
                self.hand = None;
                self.look = None;
                turn.asks = Vec::new();
                turn.say(Word::Gone);
            }
            News::Answer { ask, reply } => self.hear_answer(*ask, *reply, &mut turn),
            News::Found { ask, catch } => {
                self.hear_catch(*ask, catch);
                self.settle();
            }
        }
        turn
    }

    /// Everything is told anew.
    fn hear_told(&mut self, told: &[Told], place: &Whereabouts, turn: &mut Turn) {
        if self.is_down() {
            turn.say(Word::Back);
            if self.find.net == crate::find::Net::Looking {
                self.find.at = self.find.not_before(self.now.ms);
            }
        }
        let first = self.service == Service::New;
        self.service = Service::Well;
        let mut stood = None;
        if let Some(chosen) = self.chosen {
            stood = place_in(&self.cities, chosen);
        }
        let mut cities: Vec<City> = Vec::new();
        let mut i = 0;
        while i < told.len() {
            if let Some(one) = told.get(i) {
                if with_key(&cities, &one.key).is_none() {
                    let id = self.id_for(one, told, &cities);
                    cities.push(City {
                        id,
                        told: copy_told(one),
                    });
                }
            }
            i = i.saturating_add(1);
        }
        self.cities = cities;
        self.forget_saved();
        let disagreed = self.place.disagree;
        self.place = Place {
            here: self.with_key(&place.here),
            by_hand: place.by_hand,
            paused: place.paused,
            doubt: self.with_key(&place.doubt),
            disagree: place.disagree,
        };
        self.sort();
        self.choose_after(first, stood);
        self.settle();
        if place.disagree && !disagreed && self.is_automatic() && turn.says.is_none() {
            if let Some(here) = self.here() {
                let name = self.name_of(here);
                turn.say(Word::Disagree(name));
            }
        }
        self.look_at_errand(turn);
    }

    /// The city with this key.
    fn with_key(&self, key: &Option<Text>) -> Option<CityId> {
        match key {
            Some(key) => with_key(&self.cities, key),
            None => None,
        }
    }

    /// The number of a place that was told: that of the same city, or of the same place on
    /// earth that was found or was here without being saved, or a new one.
    fn id_for(&mut self, one: &Told, told: &[Told], new: &[City]) -> CityId {
        let mut id = with_key(&self.cities, &one.key);
        if id.is_none() {
            id = with_place(&self.cities, &one.place, told);
        }
        if id.is_none() {
            // What was found may have the same key as the city that was made of it.
            id = with_place(&self.found, &one.place, &[]);
        }
        if let Some(id) = id {
            if place_in(new, id).is_none() {
                return id;
            }
        }
        self.last_city = self.last_city.saturating_add(1);
        CityId(self.last_city)
    }

    /// A found place that is one of the cities now is not in the search's list any more.
    fn forget_saved(&mut self) {
        let mut left: Vec<City> = Vec::new();
        let mut i = 0;
        while i < self.found.len() {
            if let Some(city) = self.found.get(i) {
                if !holds_place(&self.cities, &city.told.place)
                    && place_in(&self.cities, city.id).is_none()
                {
                    left.push(City {
                        id: city.id,
                        told: copy_told(&city.told),
                    });
                }
            }
            i = i.saturating_add(1);
        }
        self.found = left;
    }

    /// Somebody is chosen after the cities have changed. If the chosen one is gone it is
    /// the one that stands in its place now.
    fn choose_after(&mut self, first: bool, stood: Option<usize>) {
        if first {
            self.chosen = None;
        }
        if self.this().is_some() {
            return;
        }
        let mut next = None;
        if let Some(stood) = stood {
            if let Some(city) = self.cities.get(stood) {
                next = Some(city.id);
            } else if let Some(city) = self.cities.get(self.cities.len().saturating_sub(1)) {
                next = Some(city.id);
            }
        }
        if next.is_some() {
            self.choose_quietly(next);
        } else {
            self.chosen = None;
            self.choose_one();
        }
    }

    /// Something that was asked has an answer.
    fn hear_answer(&mut self, ask: u32, reply: Reply, turn: &mut Turn) {
        if let Some(reading) = self.reading {
            if reading.ask == ask {
                self.reading = None;
                turn.say(match reply {
                    Reply::Done => Word::Read,
                    _ => Word::NotRead,
                });
                return;
            }
        }
        if self.find.ask == Some(ask) {
            self.hear_catch(ask, &crate::seam::Catch::Failed);
            return;
        }
        let mut about = false;
        if let Some(errand) = &self.errand {
            about = errand.ask == ask;
        }
        if !about {
            return;
        }
        match reply {
            Reply::Done => {
                let until = self.now.ms.saturating_add(SHOW_MS);
                if let Some(errand) = &mut self.errand {
                    errand.said = true;
                    errand.until = until;
                }
                self.look_at_errand(turn);
            }
            Reply::Refused => {
                if let Some(errand) = self.errand.take() {
                    turn.say(Word::NotDone(errand.doing, errand.name));
                }
            }
            Reply::Unknown => {
                if let Some(errand) = self.errand.take() {
                    turn.say(Word::NoAnswer(errand.doing, errand.name));
                }
            }
        }
    }

    /// Does a message show what is under way as done?
    fn is_shown_done(&self, doing: Doing) -> bool {
        match doing {
            Doing::Saving(id) => match place_in(&self.cities, id) {
                Some(i) => match self.cities.get(i) {
                    Some(city) => city.told.saved,
                    None => false,
                },
                None => false,
            },
            Doing::Removing(id) => place_in(&self.cities, id).is_none(),
            Doing::Setting(id) | Doing::Holding(id) => {
                self.is_here(id) && self.place.by_hand && self.place.doubt.is_none()
            }
            Doing::Finding => self.is_automatic() && self.place.here.is_some(),
            // Nothing tells when the daemon has looked.
            Doing::Looking => false,
        }
    }

    /// Ends what is under way if a message shows it done.
    fn look_at_errand(&mut self, turn: &mut Turn) {
        let mut done = false;
        if let Some(errand) = &self.errand {
            done = self.is_shown_done(errand.doing);
        }
        if done {
            self.end_errand(true, turn);
        }
    }

    /// What is under way comes to an end: a message shows it done, or time is up.
    fn end_errand(&mut self, shown: bool, turn: &mut Turn) {
        let Some(errand) = self.errand.take() else {
            return;
        };
        let name = errand.name;
        let here = match self.here() {
            Some(here) => Some(self.name_of(here)),
            None => None,
        };
        if !shown {
            turn.say(match (errand.doing, here) {
                (Doing::Looking, Some(here)) if errand.said => {
                    if same(&here, &name) {
                        Word::Still(here, self.place.disagree)
                    } else {
                        Word::YouAreIn(here, false)
                    }
                }
                (doing, _) => Word::NoAnswer(doing, name),
            });
            return;
        }
        match errand.doing {
            Doing::Saving(id) => {
                if !self.find.words.is_empty() {
                    self.find.kept = Some(id);
                }
                turn.say(Word::Saved(name));
            }
            Doing::Removing(_) => turn.say(Word::Removed(name)),
            Doing::Holding(_) => turn.say(Word::Stays(name)),
            Doing::Setting(_) | Doing::Finding | Doing::Looking => {
                if let Some(here) = here {
                    turn.say(Word::YouAreIn(here, self.place.by_hand));
                }
            }
        }
    }

    /// Chooses a place. The moved time stays if it can be shown there.
    pub fn choose(&mut self, id: CityId) {
        if is(self.chosen, id) || self.city(id).is_none() {
            return;
        }
        self.choose_quietly(Some(id));
    }

    /// The same, for the panel itself.
    pub(crate) fn choose_quietly(&mut self, id: Option<CityId>) {
        self.chosen = id;
        self.look = None;
        self.hand = None;
        self.before = None;
        self.typed = crate::shift::Typed::nothing();
        self.settle();
    }

    /// The panel opens: now, and where the owner is.
    pub fn open(&mut self, now: Now) -> Turn {
        let turn = self.pass(now);
        self.search(&Vec::new());
        self.back_to_now();
        self.before = None;
        self.hand = None;
        self.sort();
        let first = match self.cities.get(0) {
            Some(city) => Some(city.id),
            None => None,
        };
        self.choose_quietly(first);
        turn
    }

    /// Notes that the forecasts are being read.
    pub(crate) fn read(&mut self, turn: &mut Turn) {
        let ask = self.ask(None, crate::seam::Want::Read);
        self.reading = Some(crate::model::Reading {
            ask: ask.number,
            until: self.now.ms.saturating_add(READ_MS),
            was_down: self.is_down(),
        });
        turn.asks.push(ask);
    }

    /// A copy of the name of the owner's place, or nothing.
    pub(crate) fn name_of_here(&self) -> Text {
        match self.here() {
            Some(here) => self.name_of(here),
            None => copy(&Vec::new()),
        }
    }
}
