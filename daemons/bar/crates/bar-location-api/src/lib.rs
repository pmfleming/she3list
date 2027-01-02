//! Validated place identities shared by the catalog and privileged authority.
pub use bar_api::activity::location::Place;
use std::{collections::HashMap, error::Error, fmt};

/// The most bytes that each of the names of a place has.
pub const MOST_LABEL: usize = 240;

/// What a place has to be before a daemon keeps it or passes it on.
pub trait Validate {
    fn validate(&self) -> Result<(), WrongPlace>;
}

/// What of a place is wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WrongPlace {
    /// It has no name.
    Nameless,
    Name,
    Country,
    Region,
    Latitude,
    Longitude,
    Timezone,
}

impl fmt::Display for WrongPlace {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Nameless => "place name is required",
            Self::Name | Self::Country | Self::Region => "invalid place label",
            Self::Latitude | Self::Longitude => "invalid place coordinates",
            Self::Timezone => "invalid place timezone",
        })
    }
}

impl Error for WrongPlace {}

impl Validate for Place {
    fn validate(&self) -> Result<(), WrongPlace> {
        let label = |text: &str| text.len() <= MOST_LABEL && !text.chars().any(char::is_control);
        let wrong = [
            (!label(&self.name), WrongPlace::Name),
            (!label(&self.country), WrongPlace::Country),
            (!label(&self.region), WrongPlace::Region),
            (self.name.trim().is_empty(), WrongPlace::Nameless),
            (
                !(-90.0..=90.0).contains(&self.latitude),
                WrongPlace::Latitude,
            ),
            (
                !(-180.0..=180.0).contains(&self.longitude),
                WrongPlace::Longitude,
            ),
            (
                self.timezone.parse::<chrono_tz::Tz>().is_err(),
                WrongPlace::Timezone,
            ),
        ];
        match wrong.into_iter().find(|(wrong, _)| *wrong) {
            Some((_, what)) => Err(what),
            None => Ok(()),
        }
    }
}

/// Parsed once per tzdata source; both authorities resolve the same bounded chains.
pub struct TimezoneLinks(HashMap<String, String>);
impl TimezoneLinks {
    pub fn from_table(table: &str) -> Self {
        Self(
            table
                .lines()
                .filter_map(|line| {
                    let mut fields = line.split_whitespace();
                    match (fields.next(), fields.next(), fields.next()) {
                        (Some("L" | "Link"), Some(target), Some(alias)) => {
                            Some((alias.into(), target.into()))
                        }
                        _ => None,
                    }
                })
                .collect(),
        )
    }

    pub fn resolve<'a>(&'a self, mut name: &'a str) -> Option<&'a str> {
        for _ in 0..20 {
            match self.0.get(name) {
                Some(target) => name = target,
                None => return Some(name),
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_places_rejected() {
        let mut place = Place {
            name: "Amsterdam".into(),
            country: String::new(),
            region: String::new(),
            timezone: "Europe/Amsterdam".into(),
            latitude: f64::NAN,
            longitude: 4.9,
        };
        assert_eq!(place.validate(), Err(WrongPlace::Latitude));
        place.latitude = 52.4;
        place.name = "\n".into();
        assert_eq!(place.validate(), Err(WrongPlace::Name));
        place.name = " ".into();
        assert_eq!(place.validate(), Err(WrongPlace::Nameless));
        place.name = "Amsterdam".into();
        assert_eq!(place.validate(), Ok(()));
    }
}
