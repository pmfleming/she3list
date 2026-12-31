//! The record of the panel, and what can be read from it at once.

use crate::date::{Minute, local, minute};
use crate::find::Find;
use crate::seam::{Ask, CityId, Now, Told, Want};
use crate::shift::{Hand, Shift, Typed};
use crate::sun::shows;
use crate::text::{Text, copy, same};

/// How long the daemon may take to answer, in milliseconds. It gives the location
/// service half a minute.
pub const ANSWER_MS: u64 = 35_000;
/// How long a message may take that shows what was already said to be done.
pub const SHOW_MS: u64 = 2500;
/// How long reading all forecasts may take.
pub const READ_MS: u64 = 30_000;

/// One place, saved or found.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct City {
    /// Its number.
    pub id: CityId,
    /// What was told of it.
    pub told: Told,
}

/// Where the owner is.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Place {
    /// The city.
    pub here: Option<CityId>,
    /// The owner has set it.
    pub by_hand: bool,
    /// It is not looked for any more.
    pub paused: bool,
    /// This was to become the place, and nobody knows whether it did.
    pub doubt: Option<CityId>,
    /// The ways to find it do not agree.
    pub disagree: bool,
}

/// The daemon, as far as the panel knows.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Service {
    /// It has not said anything yet.
    New,
    /// It answers.
    Well,
    /// It does not answer.
    Down,
}

/// A page of the panel.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Tab {
    /// Time only.
    Time,
    /// Weather only.
    Weather,
}

/// A change that was asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Doing {
    /// A place is saved.
    Saving(CityId),
    /// A city is taken out of the list.
    Removing(CityId),
    /// A city becomes the owner's place.
    Setting(CityId),
    /// The owner's place stays by hand.
    Holding(CityId),
    /// The place is found by itself from now on.
    Finding,
    /// The place is found once more.
    Looking,
}

/// What is under way.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Errand {
    /// What.
    pub doing: Doing,
    /// The name of the city it is about, for a city that is removed has none any more.
    pub name: Text,
    /// The number of the request.
    pub ask: u32,
    /// The daemon says that it is done, but no message has shown it yet.
    pub said: bool,
    /// When it ends at the latest.
    pub until: u64,
}

/// The forecasts are being read.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Reading {
    /// The number of the request.
    pub ask: u32,
    /// When the panel gives up.
    pub until: u64,
    /// The daemon did not answer when it was asked.
    pub was_down: bool,
}

/// The record.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Model {
    /// The time of the last call.
    pub now: Now,
    /// The daemon.
    pub service: Service,
    /// The saved cities and the one where the owner is, in the order of their rows.
    pub cities: Vec<City>,
    /// What the search has found, in the order of its rows.
    pub found: Vec<City>,
    /// Where the owner is.
    pub place: Place,
    /// The chosen place.
    pub chosen: Option<CityId>,
    /// The open page.
    pub tab: Tab,
    /// What the page shows instead of now.
    pub shift: Shift,
    /// The picture is open: this was shown before.
    pub before: Option<Shift>,
    /// The digits that were typed since.
    pub typed: Typed,
    /// The hand has the picture.
    pub hand: Option<Hand>,
    /// The pointer is over this. It is shown for as long as it is.
    pub look: Option<Shift>,
    /// The search.
    pub find: Find,
    /// What is under way.
    pub errand: Option<Errand>,
    /// The forecasts are being read.
    pub reading: Option<Reading>,
    /// The number of the last place.
    pub last_city: u32,
    /// The number of the last request.
    pub last_ask: u32,
}

/// Where a place stands in a list.
pub(crate) fn place_in(list: &[City], id: CityId) -> Option<usize> {
    let mut i = 0;
    while i < list.len() {
        if let Some(city) = list.get(i) {
            if city.id == id {
                return Some(i);
            }
        }
        i = i.saturating_add(1);
    }
    None
}

/// Is it the one that is meant?
pub(crate) fn is(meant: Option<CityId>, id: CityId) -> bool {
    match meant {
        Some(meant) => meant == id,
        None => false,
    }
}

/// Is the first text sorted before the second?
fn is_before(a: &Text, b: &Text) -> bool {
    let mut i = 0;
    while i < a.len() {
        match (a.get(i), b.get(i)) {
            (Some(x), Some(y)) => {
                if *x != *y {
                    return *x < *y;
                }
            }
            _ => return false,
        }
        i = i.saturating_add(1);
    }
    a.len() < b.len()
}

impl Model {
    /// A panel that has heard nothing yet.
    pub fn new(now: Now) -> Model {
        Model {
            now,
            service: Service::New,
            cities: Vec::new(),
            found: Vec::new(),
            place: Place {
                here: None,
                by_hand: false,
                paused: false,
                doubt: None,
                disagree: false,
            },
            chosen: None,
            tab: Tab::Time,
            shift: Shift::none(),
            before: None,
            typed: Typed::nothing(),
            hand: None,
            look: None,
            find: Find::nothing(),
            errand: None,
            reading: None,
            last_city: 0,
            last_ask: 0,
        }
    }

    /// The minute it is now.
    pub fn minute(&self) -> Minute {
        minute(self.now.utc)
    }

    /// A place, saved or found.
    pub fn city(&self, id: CityId) -> Option<&City> {
        if let Some(i) = place_in(&self.cities, id) {
            return self.cities.get(i);
        }
        match place_in(&self.found, id) {
            Some(i) => self.found.get(i),
            None => None,
        }
    }

    /// The chosen place.
    pub fn this(&self) -> Option<&City> {
        match self.chosen {
            Some(id) => self.city(id),
            None => None,
        }
    }

    /// Where the owner is.
    pub fn here(&self) -> Option<&City> {
        match self.place.here {
            Some(id) => self.city(id),
            None => None,
        }
    }

    /// Is the owner there, or was there until something went wrong?
    pub fn is_here(&self, id: CityId) -> bool {
        is(self.place.here, id)
    }

    /// Is it the chosen one?
    pub fn is_chosen(&self, id: CityId) -> bool {
        is(self.chosen, id)
    }

    /// Is it perhaps where the owner is?
    pub fn is_doubted(&self, id: CityId) -> bool {
        is(self.place.doubt, id)
    }

    /// Is it one that only the search has brought?
    pub fn is_found(&self, id: CityId) -> bool {
        place_in(&self.found, id).is_some()
    }

    /// The daemon does not answer.
    pub fn is_down(&self) -> bool {
        self.service == Service::Down
    }

    /// The place is found by itself, and nothing is wrong with that.
    pub fn is_automatic(&self) -> bool {
        !self.place.by_hand && !self.place.paused && self.place.doubt.is_none()
    }

    /// What the clocks of a city show at a moment, as a local minute. `None` if they are
    /// not known or have changed by then.
    pub fn local(&self, city: &Told, at: Minute) -> Option<i64> {
        match city.clock {
            Some(clock) => shows(clock, at),
            None => None,
        }
    }

    /// How many days another city is ahead of this one at a moment; below 0 if behind.
    pub fn days_ahead(&self, city: &Told, of: &Told, at: Minute) -> Option<i64> {
        match (self.local(city, at), self.local(of, at)) {
            (Some(a), Some(b)) => {
                Some(crate::date::day_of(a).saturating_sub(crate::date::day_of(b)))
            }
            _ => None,
        }
    }

    /// How many minutes the clock of a city is ahead of another one's now.
    pub fn ahead(&self, city: &Told, of: &Told) -> Option<i64> {
        match (city.clock, of.clock) {
            (Some(a), Some(b)) => Some((a.offset as i64).saturating_sub(b.offset as i64)),
            _ => None,
        }
    }

    /// The day it is now in a city.
    pub fn today(&self, city: &Told) -> Option<i64> {
        match city.clock {
            Some(clock) => Some(crate::date::day_of(local(self.minute(), clock.offset))),
            None => None,
        }
    }

    /// Is there another place with the same name? Then the region tells them apart.
    pub fn has_twin(&self, city: &City) -> bool {
        has_twin_in(&self.cities, city) || has_twin_in(&self.found, city)
    }

    /// The name of a place, with its region if another one has the same name.
    pub fn name_of(&self, city: &City) -> Text {
        let mut name = copy(&city.told.name);
        if self.has_twin(city) && !city.told.region.is_empty() {
            // A comma and a space.
            name.push(44);
            name.push(32);
            let mut i = 0;
            while i < city.told.region.len() {
                if let Some(letter) = city.told.region.get(i) {
                    name.push(*letter);
                }
                i = i.saturating_add(1);
            }
        }
        name
    }

    /// A new number for a request.
    pub(crate) fn ask_number(&mut self) -> u32 {
        self.last_ask = self.last_ask.wrapping_add(1);
        self.last_ask
    }

    /// A request, with the key of the place it is about.
    pub(crate) fn ask(&mut self, city: Option<CityId>, want: Want) -> Ask {
        let number = self.ask_number();
        let mut key = Vec::new();
        if let Some(id) = city {
            if let Some(city) = self.city(id) {
                key = copy(&city.told.key);
            }
        }
        Ask { number, key, want }
    }

    /// The group a city belongs to: where the owner is, home, the rest.
    fn rank(&self, city: &City) -> u32 {
        if self.is_here(city.id) {
            0
        } else if city.told.home {
            1
        } else {
            2
        }
    }

    /// Does the first one stand before the second?
    fn stands_before(&self, a: &City, b: &City) -> bool {
        let (x, y) = (self.rank(a), self.rank(b));
        if x != y {
            return x < y;
        }
        if same(&a.told.sorted, &b.told.sorted) {
            return a.id.0 < b.id.0;
        }
        is_before(&a.told.sorted, &b.told.sorted)
    }

    /// Puts the cities in their order.
    pub(crate) fn sort(&mut self) {
        let mut from = 1;
        while from < self.cities.len() {
            let mut i = from;
            while i > 0 {
                let before = i.saturating_sub(1);
                let mut swap = false;
                if let (Some(a), Some(b)) = (self.cities.get(before), self.cities.get(i)) {
                    swap = self.stands_before(b, a);
                }
                if !swap {
                    break;
                }
                self.cities.swap(before, i);
                i = before;
            }
            from = from.saturating_add(1);
        }
    }

    /// The next moment at which something changes by itself, in milliseconds of
    /// [`Now::ms`]: another minute begins, a search may begin, or something has taken too
    /// long.
    pub fn due(&self) -> Option<u64> {
        let (_, gone) = crate::date::split(self.now.utc, crate::date::MINUTE_MS);
        let left = crate::date::MINUTE_MS.saturating_sub(gone) as u64;
        let mut due = self.now.ms.saturating_add(left);
        if let Some(errand) = &self.errand {
            due = least(due, errand.until);
        }
        if let Some(reading) = self.reading {
            due = least(due, reading.until);
        }
        if !self.is_down() {
            if let Some(find) = self.find.due() {
                due = least(due, find);
            }
        }
        Some(due)
    }
}

/// The smaller one.
fn least(a: u64, b: u64) -> u64 {
    if a < b { a } else { b }
}

/// Has another place in the list the same name?
fn has_twin_in(list: &[City], city: &City) -> bool {
    let mut i = 0;
    while i < list.len() {
        if let Some(other) = list.get(i) {
            if other.id != city.id && same(&other.told.name, &city.told.name) {
                return true;
            }
        }
        i = i.saturating_add(1);
    }
    false
}
