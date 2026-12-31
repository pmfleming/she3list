//! Looking for places. Saved cities are found by whoever draws the list; this is about
//! the rest of the world, which only the daemon can search.

use crate::model::{City, Model, is};
use crate::news::Turn;
use crate::seam::{Catch, CityId, Told, Want};
use crate::text::{Text, copy, same};

/// So many letters are needed to look beyond the saved cities.
pub const LETTERS: usize = 2;
/// The world is searched when no letter has come for so long, in milliseconds.
pub const REST_MS: u64 = 350;
/// Two searches begin at least this far apart. The daemon refuses more.
pub const GAP_MS: u64 = 550;
/// How long a search may take.
pub const SEARCH_MS: u64 = 15_000;

/// How far the search of the world has come.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Net {
    /// There are too few letters for it.
    Off,
    /// It is going to begin, or is under way.
    Looking,
    /// It has brought something.
    Some,
    /// It has brought nothing.
    None,
    /// There is no network.
    NoNetwork,
    /// It failed.
    Failed,
}

/// The search.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Find {
    /// The words that are looked for, without spaces around them.
    pub words: Text,
    /// How far it has come.
    pub net: Net,
    /// The words that brought what is there now.
    pub brought: Text,
    /// The number of the request that is under way.
    pub ask: Option<u32>,
    /// The words it asks for.
    pub asks: Text,
    /// When it may begin, or when the one that is under way ends at the latest.
    pub at: u64,
    /// When the last one began.
    pub last: Option<u64>,
    /// Who was chosen before the search began.
    pub before: Option<CityId>,
    /// Who was saved from this search. It is chosen when the search is cleared.
    pub kept: Option<CityId>,
}

impl Find {
    /// Nothing is looked for.
    pub(crate) fn nothing() -> Find {
        Find {
            words: Vec::new(),
            net: Net::Off,
            brought: Vec::new(),
            ask: None,
            asks: Vec::new(),
            at: 0,
            last: None,
            before: None,
            kept: None,
        }
    }

    /// When something is due by itself.
    pub(crate) fn due(&self) -> Option<u64> {
        if self.ask.is_some() || self.net == Net::Looking {
            Some(self.at)
        } else {
            None
        }
    }

    /// The first moment from `at` on at which a search may begin.
    pub(crate) fn not_before(&self, at: u64) -> u64 {
        match self.last {
            Some(last) => {
                let free = last.saturating_add(GAP_MS);
                if free > at { free } else { at }
            }
            None => at,
        }
    }
}

impl Model {
    /// Other words are looked for. They have no spaces around them.
    pub fn search(&mut self, words: &Text) {
        if same(words, &self.find.words) {
            return;
        }
        if self.find.words.is_empty() {
            self.find.before = self.chosen;
            self.find.kept = None;
        }
        self.find.words = copy(words);
        if words.is_empty() {
            self.choose_after_search();
        }
        if words.len() < LETTERS {
            self.find.net = Net::Off;
            self.find.brought = Vec::new();
            self.drop_found();
            return;
        }
        self.find.net = Net::Looking;
        if self.find.ask.is_none() {
            let soon = self.now.ms.saturating_add(REST_MS);
            self.find.at = self.find.not_before(soon);
        }
    }

    /// The search is cleared: who was saved from it is chosen, or who was chosen before.
    fn choose_after_search(&mut self) {
        let mut to = self.place.here;
        if let Some(id) = self.find.before {
            if self.is_listed(id) {
                to = Some(id);
            }
        }
        if let Some(id) = self.find.kept {
            if self.is_listed(id) {
                to = Some(id);
            }
        }
        self.find.before = None;
        self.find.kept = None;
        if to.is_some() {
            self.choose_quietly(to);
        }
    }

    /// Is it one of the cities, and not only found?
    pub(crate) fn is_listed(&self, id: CityId) -> bool {
        crate::model::place_in(&self.cities, id).is_some()
    }

    /// Forgets what was found.
    fn drop_found(&mut self) {
        self.found = Vec::new();
        self.choose_one();
    }

    /// Begins to look, if it is time for that; gives up one that takes too long.
    pub(crate) fn pass_find(&mut self, turn: &mut Turn) {
        if self.now.ms < self.find.at {
            return;
        }
        if self.find.ask.is_some() {
            self.find.ask = None;
            if self.find.net == Net::Looking {
                if same(&self.find.asks, &self.find.words) {
                    self.find.net = Net::Failed;
                    self.drop_found();
                    return;
                }
                self.find.at = self.find.not_before(self.now.ms);
            }
        }
        if self.find.net != Net::Looking || self.now.ms < self.find.at {
            return;
        }
        let words = copy(&self.find.words);
        let ask = self.ask(None, Want::Search(copy(&words)));
        self.find.ask = Some(ask.number);
        self.find.asks = words;
        self.find.last = Some(self.now.ms);
        self.find.at = self.now.ms.saturating_add(SEARCH_MS);
        turn.asks.push(ask);
    }

    /// A search has ended.
    pub(crate) fn hear_catch(&mut self, ask: u32, catch: &Catch) {
        match self.find.ask {
            Some(under_way) if under_way == ask => {}
            _ => return,
        }
        self.find.ask = None;
        if self.find.net != Net::Looking {
            return;
        }
        if !same(&self.find.asks, &self.find.words) {
            // Other words stand there by now.
            self.find.at = self.find.not_before(self.now.ms);
            return;
        }
        match catch {
            Catch::Places(places) => self.take_places(places),
            Catch::NoNetwork => {
                self.find.net = Net::NoNetwork;
                self.drop_found();
            }
            Catch::Failed => {
                self.find.net = Net::Failed;
                self.drop_found();
            }
        }
    }

    /// Takes over what was found. Who was there before keeps its number and its place, so
    /// that nothing jumps while more letters come.
    fn take_places(&mut self, places: &[Told]) {
        let mut found: Vec<City> = Vec::new();
        let mut i = 0;
        while i < self.found.len() {
            if let Some(old) = self.found.get(i) {
                if let Some(told) = told_at(places, &old.told.place) {
                    found.push(City {
                        id: old.id,
                        told: copy_told(told),
                    });
                }
            }
            i = i.saturating_add(1);
        }
        let mut i = 0;
        while i < places.len() {
            if let Some(told) = places.get(i) {
                if !holds_place(&found, &told.place) && !holds_place(&self.cities, &told.place) {
                    self.last_city = self.last_city.saturating_add(1);
                    found.push(City {
                        id: CityId(self.last_city),
                        told: copy_told(told),
                    });
                }
            }
            i = i.saturating_add(1);
        }
        self.find.net = if found.is_empty() {
            Net::None
        } else {
            Net::Some
        };
        self.find.brought = copy(&self.find.words);
        self.found = found;
        self.choose_one();
    }

    /// Somebody is always chosen if there is anybody.
    pub(crate) fn choose_one(&mut self) {
        if self.this().is_some() {
            return;
        }
        let first = match self.cities.get(0) {
            Some(city) => Some(city.id),
            None => match self.found.get(0) {
                Some(city) => Some(city.id),
                None => None,
            },
        };
        self.choose_quietly(first);
    }

    /// Whoever draws the list says which places it shows. One of them is chosen.
    pub fn is_seen(&mut self, shown: &[CityId]) {
        let mut i = 0;
        while i < shown.len() {
            if let Some(id) = shown.get(i) {
                if is(self.chosen, *id) {
                    return;
                }
            }
            i = i.saturating_add(1);
        }
        let mut first = None;
        if let Some(id) = shown.get(0) {
            if self.city(*id).is_some() {
                first = Some(*id);
            }
        }
        if first.is_some() {
            self.choose_quietly(first);
        }
    }
}

/// What was told of the place with this text.
fn told_at<'a>(places: &'a [Told], place: &Text) -> Option<&'a Told> {
    let mut i = 0;
    while i < places.len() {
        if let Some(told) = places.get(i) {
            if !place.is_empty() && same(&told.place, place) {
                return Some(told);
            }
        }
        i = i.saturating_add(1);
    }
    None
}

/// Is this place in the list?
pub(crate) fn holds_place(list: &[City], place: &Text) -> bool {
    let mut i = 0;
    while i < list.len() {
        if let Some(city) = list.get(i) {
            if !place.is_empty() && same(&city.told.place, place) {
                return true;
            }
        }
        i = i.saturating_add(1);
    }
    false
}

/// A copy of what was told.
pub(crate) fn copy_told(told: &Told) -> Told {
    Told {
        key: copy(&told.key),
        place: copy(&told.place),
        name: copy(&told.name),
        sorted: copy(&told.sorted),
        region: copy(&told.region),
        country: copy(&told.country),
        zone: copy(&told.zone),
        short: copy(&told.short),
        clock: told.clock,
        home: told.home,
        saved: told.saved,
        sun: copy_all(&told.sun),
        sky: copy_sky(&told.sky),
    }
}

/// A copy of a list of plain things.
fn copy_all<T: Copy>(list: &[T]) -> Vec<T> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < list.len() {
        if let Some(one) = list.get(i) {
            out.push(*one);
        }
        i = i.saturating_add(1);
    }
    out
}

/// A copy of the weather.
fn copy_sky(sky: &crate::seam::Sky) -> crate::seam::Sky {
    use crate::seam::{Forecast, Sky};
    match sky {
        Sky::None => Sky::None,
        Sky::Waiting => Sky::Waiting,
        Sky::Failed => Sky::Failed,
        Sky::Read(forecast) => Sky::Read(Forecast {
            read: forecast.read,
            now: forecast.now,
            hours: copy_all(&forecast.hours),
            days: copy_all(&forecast.days),
        }),
    }
}
