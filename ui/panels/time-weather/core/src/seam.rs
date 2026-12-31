//! What the panel needs to be told, and what it asks to be done. `../SPECS.md`,
//! section 2, has a table that says which message of the daemon stands behind each of
//! these. Nothing here is a wire format: whoever connects the daemon maps its messages
//! onto these types.

use crate::date::Minute;
use crate::text::Text;

/// What time it is, twice.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Now {
    /// Milliseconds of a clock that only goes up. Waits are measured by it.
    pub ms: u64,
    /// Milliseconds since 1970 by the clock on the wall, UTC. It can be set, and can go
    /// back.
    pub utc: i64,
}

/// A place, by a number that the core gives it. It stays while the panel runs, also
/// when a found place is saved.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct CityId(pub u32);

/// How far the clocks of a place are from UTC.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Clock {
    /// So many minutes ahead, or behind if below 0. It holds now.
    pub offset: i32,
    /// The first moment at which it does not hold any more, if that is known. Nothing is
    /// known of the time after it.
    pub until: Option<Minute>,
}

/// The sun on one day.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Light {
    /// Nothing was told.
    Unknown,
    /// It does not set.
    Always,
    /// It does not rise.
    Never,
    /// It rises and sets.
    Day {
        /// When it rises.
        up: Minute,
        /// When it sets.
        down: Minute,
    },
}

/// The sun on one day in one place.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct SunDay {
    /// The day there, counted from 1970.
    pub day: i64,
    /// The sun.
    pub light: Light,
}

/// The air at some time. What was not told is `None`, and never a 0.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Air {
    /// Tenths of a degree Celsius.
    pub warm: Option<i32>,
    /// How it feels, in tenths of a degree.
    pub feels: Option<i32>,
    /// The sky, by the number the World Meteorological Organization gives it.
    pub code: Option<u32>,
    /// The sun is up.
    pub light: bool,
    /// How likely rain or snow is, in percent.
    pub chance: Option<u32>,
    /// How much falls in an hour, in hundredths of a millimetre.
    pub falls: Option<u32>,
    /// The wind in km/h.
    pub wind: Option<u32>,
}

/// A foretold hour.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Hour {
    /// When it begins.
    pub at: Minute,
    /// The air in it.
    pub air: Air,
}

/// A foretold day.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Day {
    /// The day there, counted from 1970.
    pub day: i64,
    /// The highest temperature, in tenths of a degree.
    pub high: Option<i32>,
    /// The lowest.
    pub low: Option<i32>,
    /// The sky, see [`Air::code`].
    pub code: Option<u32>,
    /// How likely rain or snow is, in percent.
    pub chance: Option<u32>,
}

/// What is known of the weather in one place.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Forecast {
    /// When it was read.
    pub read: Minute,
    /// What was measured then.
    pub now: Option<Air>,
    /// The hours after it, the first one first. Some may be missing.
    pub hours: Vec<Hour>,
    /// The days, the first one first. Some may be missing.
    pub days: Vec<Day>,
}

/// The weather in one place.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub enum Sky {
    /// It has none: nobody reads a forecast for it.
    None,
    /// Its first forecast is being read.
    Waiting,
    /// No forecast could be read yet.
    Failed,
    /// This is known.
    Read(Forecast),
}

/// What is told of one place. An empty text means that nothing was told.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Told {
    /// The daemon's name for it.
    pub key: Text,
    /// A text that is the same for the same place on earth, saved or found. The core only
    /// compares it. Empty if the place is not known.
    pub place: Text,
    /// What it is called.
    pub name: Text,
    /// The name in the letters it is sorted by.
    pub sorted: Text,
    /// The region it is in.
    pub region: Text,
    /// The country.
    pub country: Text,
    /// The name of its time zone.
    pub zone: Text,
    /// The short name of the zone, such as "CET".
    pub short: Text,
    /// Its clock.
    pub clock: Option<Clock>,
    /// It is home.
    pub home: bool,
    /// It is saved. A place that is not is only here because the owner is there, or
    /// because the search has found it.
    pub saved: bool,
    /// The sun on the days that are known, the first one first.
    pub sun: Vec<SunDay>,
    /// The weather.
    pub sky: Sky,
}

/// Where the owner is. Texts are keys.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Whereabouts {
    /// The place, which is one of the cities.
    pub here: Option<Text>,
    /// The owner has set it. Else it was found.
    pub by_hand: bool,
    /// The place is not looked for any more, because something went wrong.
    pub paused: bool,
    /// This was to become the place, and nobody knows whether it did.
    pub doubt: Option<Text>,
    /// The ways to find the place do not agree.
    pub disagree: bool,
}

/// What became of something that was asked.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Reply {
    /// It was done.
    Done,
    /// It was not done, and that is certain.
    Refused,
    /// No answer came in time. It may have been done.
    Unknown,
}

/// What a search has brought.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub enum Catch {
    /// These places, the best one first. None of them is saved.
    Places(Vec<Told>),
    /// There is no network.
    NoNetwork,
    /// It failed.
    Failed,
}

/// What the panel is told.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub enum News {
    /// Everything there is to know about all cities. Who is missing was removed.
    Told {
        /// The cities, in any order.
        cities: Vec<Told>,
        /// Where the owner is.
        place: Whereabouts,
    },
    /// The daemon does not answer.
    Down,
    /// The answer to an [`Ask`].
    Answer {
        /// Its number.
        ask: u32,
        /// What became of it.
        reply: Reply,
    },
    /// The answer to a [`Want::Search`].
    Found {
        /// Its number.
        ask: u32,
        /// What it brought.
        catch: Catch,
    },
}

/// What the panel wants.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub enum Want {
    /// Read the forecasts of all cities and tell everything, then answer. About none.
    Read,
    /// Look for places with these words. About none.
    Search(Text),
    /// Save a found place, or the one where the owner is.
    Save,
    /// Take a city out of the list.
    Remove,
    /// This is where the owner is from now on. The computer's clock follows.
    Here,
    /// The same, for the place where the owner is already: it stays.
    Hold,
    /// Find the place by itself from now on. About none.
    Find,
    /// Find it once more. About none.
    Look,
}

/// Something the panel asks to be done.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Ask {
    /// Its number, which comes back with the answer.
    pub number: u32,
    /// The key of the place it is about; empty if it is about none.
    pub key: Text,
    /// What is wanted.
    pub want: Want,
}
