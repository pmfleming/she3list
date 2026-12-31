//! A made-up daemon. It does what the real one does and also what `SPECS.md` says the
//! real one still lacks. The cities are well known; the weather, the hours of the sun
//! and whoever is said to be there are invented here.

use frame::text::folded;
use kit_core::desk::words::{letters, string};
use time_weather_core::date::{DAY, HOUR, MINUTE_MS, Minute, day_of, floor, local, moment};
use time_weather_core::seam::{
    Air, Ask, Catch, Clock, Day, Forecast, Hour, Light, News, Reply, Sky, SunDay, Told, Want,
    Whereabouts,
};
use time_weather_core::text::Text;

use crate::source::Source;

/// How long reading all forecasts takes, in milliseconds.
const READS: u64 = 1200;
/// A search of the world.
const SEARCHES: u64 = 750;
/// Saving or removing a city.
const SAVES: u64 = 800;
/// The first forecast of a city that was just saved.
const FIRST_FORECAST: u64 = 900;
/// Finding or setting the owner's place.
const FINDS: u64 = 1300;
/// When the made-up day begins, in minutes since 1970: Tuesday 19 January 2027, 07:12.
pub const MORNING: Minute = 20_837 * DAY + 432;

/// A city of the made-up world.
struct Place {
    key: &'static str,
    name: &'static str,
    region: &'static str,
    country: &'static str,
    zone: &'static str,
    short: &'static str,
    /// Minutes ahead of UTC.
    offset: i32,
    /// Sunrise and sunset in minutes of the day; `None` where it does not rise.
    sun: Option<(i64, i64)>,
    /// The temperature on average, and how far the day goes above it.
    warm: (f64, f64),
    /// The sky of the 24 hours to come.
    sky: [u32; 24],
}

macro_rules! place {
    ($key:literal, $name:literal, $region:literal, $country:literal, $zone:literal,
     $short:literal, $offset:literal, $sun:expr, $warm:expr, $sky:expr) => {
        Place {
            key: $key,
            name: $name,
            region: $region,
            country: $country,
            zone: $zone,
            short: $short,
            offset: $offset,
            sun: $sun,
            warm: $warm,
            sky: $sky,
        }
    };
}

/// Rain that comes and goes on a mild day.
const SHOWERS: [u32; 24] = [
    2, 3, 51, 51, 3, 61, 61, 80, 3, 2, 1, 2, 3, 51, 3, 3, 2, 0, 0, 1, 2, 3, 3, 51,
];
/// Rain all day.
const WET: [u32; 24] = [
    61, 61, 63, 63, 65, 63, 61, 61, 61, 51, 51, 61, 63, 61, 51, 51, 61, 61, 51, 53, 53, 51, 51, 61,
];
/// Not a drop.
const FAIR: [u32; 24] = [
    0, 0, 0, 0, 1, 1, 2, 2, 1, 0, 0, 0, 0, 0, 0, 1, 2, 3, 3, 3, 2, 1, 1, 0,
];
/// Clouds at first, then the sun.
const CLEARING: [u32; 24] = [
    3, 3, 3, 3, 2, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0,
];
/// Drizzle and fog.
const GREY: [u32; 24] = [
    51, 51, 3, 3, 3, 3, 51, 53, 51, 3, 3, 45, 45, 45, 45, 45, 45, 3, 2, 1, 1, 1, 2, 2,
];
/// Snow.
const SNOW: [u32; 24] = [
    73, 73, 71, 3, 3, 2, 0, 0, 1, 1, 3, 71, 73, 75, 73, 71, 3, 3, 2, 1, 0, 0, 1, 2,
];
/// A storm in the evening.
const STORM: [u32; 24] = [
    1, 1, 2, 2, 3, 3, 80, 81, 95, 95, 80, 3, 3, 2, 1, 1, 0, 0, 1, 1, 2, 3, 80, 80,
];

/// Those that can be saved when the day begins, and those the search can find.
#[rustfmt::skip]
const WORLD: [Place; 24] = [
    place!("lisbon", "Lisbon", "", "Portugal", "Europe/Lisbon", "WET", 0, Some((470, 1059)), (12.4, 3.1), SHOWERS),
    place!("berlin", "Berlin", "", "Germany", "Europe/Berlin", "CET", 60, Some((487, 986)), (7.1, 1.6), WET),
    place!("tokyo", "Tokyo", "", "Japan", "Asia/Tokyo", "JST", 540, Some((408, 1017)), (17.6, 3.2), GREY),
    place!("seoul", "Seoul", "", "South Korea", "Asia/Seoul", "KST", 540, Some((464, 1063)), (8.8, 5.4), FAIR),
    place!("mexico", "Mexico City", "", "Mexico", "America/Mexico_City", "CST", -360, Some((432, 1100)), (13.4, 7.2), CLEARING),
    place!("harbin", "Harbin", "Heilongjiang", "China", "Asia/Shanghai", "CST", 480, Some((430, 963)), (-6.2, 3.4), SNOW),
    place!("longyearbyen", "Longyearbyen", "Svalbard", "Norway", "Arctic/Longyearbyen", "CET", 60, None, (-11.5, 1.2), SNOW),
    place!("prague", "Prague", "", "Czechia", "Europe/Prague", "CET", 60, Some((473, 988)), (5.2, 2.4), GREY),
    place!("delhi", "Delhi", "", "India", "Asia/Kolkata", "IST", 330, Some((434, 1069)), (15.2, 6.4), FAIR),
    place!("porto", "Porto", "Norte", "Portugal", "Europe/Lisbon", "WET", 0, Some((477, 1052)), (11.1, 2.3), SHOWERS),
    place!("lisbon-ohio", "Lisbon", "Ohio", "United States", "America/New_York", "EST", -300, Some((463, 1048)), (1.0, 3.0), SNOW),
    place!("lisbon-maine", "Lisbon", "Maine", "United States", "America/New_York", "EST", -300, Some((430, 995)), (-4.0, 3.0), SNOW),
    place!("lisbon-dakota", "Lisbon", "North Dakota", "United States", "America/Chicago", "CST", -360, Some((484, 1040)), (-9.0, 4.0), SNOW),
    place!("new-lisbon", "New Lisbon", "Wisconsin", "United States", "America/Chicago", "CST", -360, Some((446, 1010)), (-5.0, 4.0), SNOW),
    place!("toronto", "Toronto", "Ontario", "Canada", "America/Toronto", "EST", -300, Some((465, 1035)), (-2.0, 2.5), SNOW),
    place!("torino", "Turin", "Piedmont", "Italy", "Europe/Rome", "CET", 60, Some((479, 1035)), (3.0, 4.0), GREY),
    place!("toulouse", "Toulouse", "Occitania", "France", "Europe/Paris", "CET", 60, Some((497, 1068)), (7.0, 4.0), SHOWERS),
    place!("lima", "Lima", "", "Peru", "America/Lima", "PET", -300, Some((354, 1119)), (22.0, 3.0), FAIR),
    place!("cairo", "Cairo", "", "Egypt", "Africa/Cairo", "EET", 120, Some((411, 1042)), (15.0, 5.0), FAIR),
    place!("accra", "Accra", "", "Ghana", "Africa/Accra", "GMT", 0, Some((368, 1073)), (27.0, 4.0), STORM),
    place!("nairobi", "Nairobi", "", "Kenya", "Africa/Nairobi", "EAT", 180, Some((398, 1126)), (19.0, 6.0), FAIR),
    place!("auckland", "Auckland", "", "New Zealand", "Pacific/Auckland", "NZDT", 780, Some((379, 1240)), (19.0, 4.0), SHOWERS),
    place!("seattle", "Seattle", "Washington", "United States", "America/Los_Angeles", "PST", -480, Some((473, 1006)), (6.0, 2.0), WET),
    place!("bogota", "Bogotá", "", "Colombia", "America/Bogota", "-05", -300, Some((369, 1084)), (13.0, 5.0), STORM),
];

fn world(key: &str) -> &'static Place {
    let found = WORLD.iter().find(|it| it.key == key);
    found.expect("only a city of the made-up world is asked for")
}

/// How likely it is to rain or snow under a sky, in percent; how much falls in an hour,
/// in hundredths of a millimetre.
fn falls(sky: u32) -> (u32, u32) {
    match sky {
        51 => (38, 10),
        53 => (58, 40),
        61 => (74, 90),
        63 => (88, 260),
        65 => (96, 520),
        71 => (52, 30),
        73 => (81, 110),
        75 => (94, 240),
        80 => (66, 120),
        81 => (79, 310),
        95 => (90, 640),
        3 => (14, 0),
        2 => (7, 0),
        _ => (2, 0),
    }
}

impl Place {
    fn clock(&self) -> Clock {
        Clock {
            offset: self.offset,
            until: None,
        }
    }

    /// Is the sun up at this minute of the day?
    fn is_light(&self, minute: i64) -> bool {
        self.sun
            .is_some_and(|(up, down)| minute >= up && minute < down)
    }

    /// The temperature at a time of the day, in tenths of a degree.
    fn warm(&self, minute: i64) -> i32 {
        // Warmest at half past two.
        let turn = (minute - 870) as f64 / DAY as f64 * std::f64::consts::TAU;
        ((self.warm.0 + self.warm.1 * turn.cos()) * 10.).round() as i32
    }

    fn air(&self, shown: i64, sky: u32, hour: u32) -> Air {
        let minute = shown.rem_euclid(DAY);
        let (chance, falls) = falls(sky);
        let warm = self.warm(minute);
        // Heavy rain cools the air a little.
        let warm = warm - (falls / 60) as i32;
        Air {
            warm: Some(warm),
            feels: Some(warm - 10 - (hour % 3) as i32 * 9),
            code: Some(sky),
            light: self.is_light(minute),
            chance: Some(chance),
            falls: Some(falls),
            wind: Some(9 + hour * 7 % 17),
        }
    }

    /// What was read at a moment.
    fn forecast(&self, read: Minute) -> Forecast {
        let now = local(read, self.offset);
        let begins = floor(now, HOUR);
        let today = day_of(now);
        let hour = |at: usize| {
            let shown = begins + at as i64 * HOUR;
            Hour {
                at: moment(shown, self.offset),
                air: self.air(shown + HOUR / 2, self.sky[at], at as u32),
            }
        };
        let day = |on: usize| {
            const ASIDE: [f64; 7] = [0., -1.4, -2.8, 0.9, 2.6, 1.2, -0.7];
            let sky = self.sky[on * 5 % 24];
            let (mid, swing) = (self.warm.0 + ASIDE[on], self.warm.1);
            Day {
                day: today + on as i64,
                high: Some(((mid + swing) * 10.).round() as i32),
                low: Some(((mid - swing * 1.2) * 10.).round() as i32),
                code: Some(sky),
                chance: Some(falls(sky).0),
            }
        };
        Forecast {
            read,
            now: Some(self.air(now, self.sky[0], 1)),
            hours: (0..24).map(hour).collect(),
            days: (0..7).map(day).collect(),
        }
    }

    /// Nine days of sun.
    fn sun(&self, now: Minute) -> Vec<SunDay> {
        let today = day_of(local(now, self.offset));
        let day = |on: i64| SunDay {
            day: today + on,
            light: match self.sun {
                None => Light::Never,
                Some((up, down)) => {
                    let begins = moment((today + on) * DAY, self.offset);
                    Light::Day {
                        up: begins + up - on / 2,
                        down: begins + down + on,
                    }
                }
            },
        };
        (0..9).map(day).collect()
    }

    fn told(&self) -> Told {
        Told {
            key: letters(self.key),
            place: letters(self.key),
            name: letters(self.name),
            sorted: letters(&folded(self.name)),
            region: letters(self.region),
            country: letters(self.country),
            zone: letters(self.zone),
            short: letters(self.short),
            clock: Some(self.clock()),
            home: false,
            saved: false,
            sun: Vec::new(),
            sky: Sky::None,
        }
    }
}

/// What the made-up daemon has yet to do.
enum Work {
    /// Answer this.
    Ask(Ask),
    /// The forecast of a city that was just saved is there.
    Forecast(Text),
}

/// The made-up daemon.
pub struct Pretend {
    pub(crate) cities: Vec<Told>,
    pub(crate) place: Whereabouts,
    works: Vec<(u64, Work)>,
    /// It takes requests and never answers.
    pub(crate) mute: bool,
    /// The world cannot be reached.
    pub(crate) off: bool,
    began: Minute,
}

impl Pretend {
    /// An ordinary morning: five cities, home not being where the owner is.
    pub fn morning() -> Self {
        let mut all = Self {
            cities: Vec::new(),
            place: Whereabouts {
                here: Some(letters("lisbon")),
                by_hand: false,
                paused: false,
                doubt: None,
                disagree: false,
            },
            works: Vec::new(),
            mute: false,
            off: false,
            began: MORNING,
        };
        for key in ["lisbon", "berlin", "seoul", "mexico", "tokyo"] {
            all.add(key);
        }
        all.of("berlin").home = true;
        all
    }

    /// The clock on the wall begins at this moment.
    #[must_use]
    pub fn since(mut self, minute: Minute) -> Self {
        self.began = minute;
        let cities = std::mem::take(&mut self.cities);
        for city in cities {
            self.add(&string(&city.place));
            if city.home {
                self.of(&string(&city.place)).home = true;
            }
        }
        self
    }

    /// Saves a city, with its forecast.
    pub(crate) fn add(&mut self, key: &str) {
        let place = world(key);
        self.cities.push(Told {
            saved: true,
            sun: place.sun(self.began),
            sky: Sky::Read(place.forecast(self.began - 11)),
            ..place.told()
        });
    }

    pub(crate) fn of(&mut self, key: &str) -> &mut Told {
        let key = letters(key);
        let found = self.cities.iter_mut().find(|it| it.key == key);
        found.expect("only a saved city is asked for")
    }

    /// The forecast of a city, to be made worse.
    pub(crate) fn forecast(&mut self, key: &str) -> &mut Forecast {
        match &mut self.of(key).sky {
            Sky::Read(forecast) => forecast,
            _ => panic!("it has none"),
        }
    }

    /// Everything about all cities.
    pub(crate) fn told(&self) -> News {
        News::Told {
            cities: self.cities.clone(),
            place: self.place.clone(),
        }
    }

    fn minute(&self, now: u64) -> Minute {
        self.began + (now / MINUTE_MS as u64) as Minute
    }

    /// The places that have these words: first those whose names begin with them.
    pub(crate) fn find(&self, words: &str) -> Vec<Told> {
        let words = folded(words);
        let begins = |text: &str, word: &str| {
            let text = folded(text);
            text.split([' ', '-']).any(|it| it.starts_with(word))
        };
        let new = |it: &&Place| !self.cities.iter().any(|city| string(&city.place) == it.key);
        let fits = |it: &&Place| {
            let mut parts = words.split([' ', ',']).filter(|it| !it.is_empty());
            parts.all(|word| {
                [it.name, it.region, it.country]
                    .iter()
                    .any(|text| begins(text, word))
            })
        };
        let mut all: Vec<_> = WORLD.iter().filter(new).filter(fits).collect();
        all.sort_by_key(|it| !folded(it.name).starts_with(&words));
        all.truncate(12);
        all.into_iter().map(Place::told).collect()
    }

    /// Does what was asked, and tells of it.
    fn obey(&mut self, ask: &Ask, now: u64) -> Vec<News> {
        let answer = |reply| News::Answer {
            ask: ask.number,
            reply,
        };
        let minute = self.minute(now);
        let known = self.cities.iter().position(|it| it.key == ask.key);
        match &ask.want {
            Want::Search(words) => {
                let catch = if self.off {
                    Catch::NoNetwork
                } else {
                    Catch::Places(self.find(&string(words)))
                };
                return vec![News::Found {
                    ask: ask.number,
                    catch,
                }];
            }
            Want::Read => {
                for city in &mut self.cities {
                    let place = world(&string(&city.place));
                    city.sun = place.sun(minute);
                    city.sky = Sky::Read(place.forecast(minute));
                }
            }
            Want::Remove => {
                let Some(at) = known else {
                    return vec![answer(Reply::Refused)];
                };
                self.cities.remove(at);
            }
            Want::Here | Want::Hold => {
                if known.is_none() {
                    return vec![answer(Reply::Refused)];
                }
                self.place.here = Some(ask.key.clone());
                self.place.by_hand = true;
                (self.place.paused, self.place.doubt) = (false, None);
            }
            Want::Find => {
                self.place = Whereabouts {
                    here: self.cities.first().map(|it| it.key.clone()),
                    by_hand: false,
                    paused: false,
                    doubt: None,
                    disagree: self.place.disagree,
                };
            }
            Want::Save | Want::Look => {}
        }
        vec![self.told(), answer(Reply::Done)]
    }

    /// Saves a found place, whose key is the place itself.
    fn save(&mut self, ask: &Ask, now: u64) -> Vec<News> {
        let place = &ask.key;
        let known = self.cities.iter().any(|it| it.place == *place);
        if known {
            return vec![News::Answer {
                ask: ask.number,
                reply: Reply::Refused,
            }];
        }
        let minute = self.minute(now);
        let made = world(&string(place));
        self.cities.push(Told {
            saved: true,
            sun: made.sun(minute),
            sky: Sky::Waiting,
            ..made.told()
        });
        let later = now + FIRST_FORECAST;
        self.works.push((later, Work::Forecast(place.clone())));
        let done = News::Answer {
            ask: ask.number,
            reply: Reply::Done,
        };
        vec![self.told(), done]
    }

    fn finish(&mut self, work: &Work, now: u64) -> Vec<News> {
        match work {
            Work::Ask(ask) if ask.want == Want::Save => self.save(ask, now),
            Work::Ask(ask) => self.obey(ask, now),
            Work::Forecast(key) => {
                let minute = self.minute(now);
                for city in self.cities.iter_mut().filter(|it| it.key == *key) {
                    let place = world(&string(&city.place));
                    city.sky = Sky::Read(place.forecast(minute));
                }
                vec![self.told()]
            }
        }
    }
}

impl Source for Pretend {
    fn ask(&mut self, now: u64, ask: Ask) {
        if self.mute {
            return;
        }
        let takes = match ask.want {
            Want::Read => READS,
            Want::Search(_) => SEARCHES,
            Want::Save | Want::Remove => SAVES,
            Want::Here | Want::Hold | Want::Find | Want::Look => FINDS,
        };
        self.works.push((now + takes, Work::Ask(ask)));
    }

    fn utc(&self, now: u64) -> i64 {
        self.began * MINUTE_MS + now as i64
    }

    fn due(&self) -> Option<u64> {
        self.works.iter().map(|(due, _)| *due).min()
    }

    fn pass(&mut self, now: u64) -> Vec<News> {
        let works = std::mem::take(&mut self.works);
        let (due, later): (Vec<_>, Vec<_>) = works.into_iter().partition(|(due, _)| *due <= now);
        self.works = later;
        (due.iter())
            .flat_map(|(_, work)| self.finish(work, now))
            .collect()
    }
}
