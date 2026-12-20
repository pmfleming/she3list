//! Durable saved cities. Declarative sources are imported once, never replayed on refresh.
use super::{
    config::{ActivityConfig, WeatherConfig},
    locations::{Location, home_place, same_place},
    model::{WeatherState, WorldClockState},
};
use crate::{location_place::Place, paths::save_json_atomic};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::Path};

pub(crate) const HOME: &str = "weather:home";
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct City {
    pub id: String,
    pub place: Place,
    pub has_coordinates: bool,
    pub weather: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Catalog {
    pub version: u32,
    pub revision: u64,
    pub next_id: u64,
    pub cities: Vec<City>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct CatalogInfo {
    pub revision: u64,
    pub writable: bool,
}
impl Catalog {
    pub(crate) fn protected_home() -> Self {
        Self::seed(&ActivityConfig::default())
    }
    fn seed(config: &ActivityConfig) -> Self {
        let mut cities = vec![City {
            id: HOME.into(),
            place: home_place(),
            has_coordinates: true,
            weather: true,
        }];
        for weather in config.configured_weather_locations().iter() {
            let timezone = if weather.timezone == "auto" {
                tzf_rs::DefaultFinder::new()
                    .get_tz_name(weather.longitude, weather.latitude)
                    .to_owned()
            } else {
                weather.timezone.clone()
            };
            let place = Place {
                name: weather.location.clone(),
                country: String::new(),
                region: String::new(),
                timezone,
                latitude: weather.latitude,
                longitude: weather.longitude,
            };
            if same_place(&place, &home_place()) {
                continue;
            }
            let id = if weather.id == "home" {
                "weather:imported-home".into()
            } else {
                format!("weather:{}", weather.id)
            };
            cities.push(City {
                id,
                place,
                has_coordinates: true,
                weather: true,
            });
        }
        let mut clocks = config.world_clocks.clone();
        clocks.sort_by(|a, b| (&a.timezone, &a.label).cmp(&(&b.timezone, &b.label)));
        let mut zones: HashSet<String> = cities.iter().map(|c| c.place.timezone.clone()).collect();
        for clock in clocks {
            if !zones.insert(clock.timezone.clone()) {
                continue;
            }
            let name = if clock.label.is_empty() {
                clock
                    .timezone
                    .rsplit('/')
                    .next()
                    .unwrap_or("")
                    .replace('_', " ")
            } else {
                clock.label
            };
            cities.push(City {
                id: format!("clock:{}", clock.timezone),
                place: Place {
                    name,
                    country: String::new(),
                    region: String::new(),
                    timezone: clock.timezone,
                    latitude: 0.0,
                    longitude: 0.0,
                },
                has_coordinates: false,
                weather: false,
            });
        }
        Self {
            version: 1,
            revision: 1,
            next_id: 1,
            cities,
        }
    }
    pub async fn load_or_import(path: &Path, config: &ActivityConfig) -> Result<Self> {
        // Bounded/no-symlink native reader; missing is the only import condition.
        let bytes = shelllist_daemon_core::read_bytes_bounded(path, 256 * 1024)?;
        let value = match bytes {
            Some(bytes) => serde_json::from_slice(&bytes).context("invalid city store")?,
            None => Self::seed(config),
        };
        value.validate()?;
        if !path.exists() {
            save_json_atomic(path, &value).await?;
        }
        Ok(value)
    }
    fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1 && self.revision > 0 && self.next_id > 0 && self.cities.len() <= 32,
            "unsupported or oversized city store"
        );
        let mut ids = HashSet::new();
        for city in &self.cities {
            city.place.validate()?;
            ensure!(
                city.id.len() <= 240 && city.id != "current-location" && ids.insert(&city.id),
                "invalid city identity"
            );
        }
        let home = self
            .cities
            .iter()
            .find(|c| c.id == HOME)
            .context("Home missing")?;
        // Home is whichever city holds its ID; seeding chose it, not this check.
        ensure!(
            home.weather && home.has_coordinates,
            "Home needs coordinates and weather"
        );
        Ok(())
    }
    pub fn add(&self, place: Place, revision: u64) -> Result<(Self, String)> {
        ensure!(
            revision == self.revision,
            "City list changed; refresh before saving"
        );
        place.validate()?;
        if let Some(existing) = self
            .cities
            .iter()
            .find(|c| c.has_coordinates && same_place(&c.place, &place))
        {
            return Ok((self.clone(), existing.id.clone()));
        }
        ensure!(
            self.cities.len() < 32,
            "At most 32 saved cities (including Home) are supported"
        );
        let mut next = self.clone();
        let id = format!("city:{}", next.next_id);
        next.next_id = next.next_id.checked_add(1).context("city ID exhausted")?;
        next.revision = next
            .revision
            .checked_add(1)
            .context("city revision exhausted")?;
        next.cities.push(City {
            id: id.clone(),
            place,
            has_coordinates: true,
            weather: true,
        });
        next.validate()?;
        Ok((next, id))
    }
    pub fn remove(&self, id: &str, revision: u64) -> Result<Self> {
        ensure!(
            id != HOME && id != "current-location",
            "Home and Current location cannot be removed"
        );
        ensure!(
            revision == self.revision,
            "City list changed; refresh before removing"
        );
        ensure!(
            self.cities.iter().any(|c| c.id == id),
            "City no longer exists"
        );
        let mut next = self.clone();
        next.cities.retain(|c| c.id != id);
        next.revision = next
            .revision
            .checked_add(1)
            .context("city revision exhausted")?;
        next.validate()?;
        Ok(next)
    }
    pub fn weather_configs(&self) -> Vec<WeatherConfig> {
        self.cities
            .iter()
            .filter(|c| c.weather)
            .map(|c| WeatherConfig {
                id: c.id.clone(),
                location: c.place.name.clone(),
                home: c.id == HOME,
                latitude: c.place.latitude,
                longitude: c.place.longitude,
                timezone: c.place.timezone.clone(),
            })
            .collect()
    }
    pub fn project(
        &self,
        forecasts: &[WeatherState],
        instant: chrono::DateTime<chrono::Utc>,
    ) -> Vec<Location> {
        self.cities
            .iter()
            .map(|city| {
                let mut clock =
                    WorldClockState::at(&city.place.timezone, &city.place.name, instant)
                        .unwrap_or_default();
                clock.city = city.place.name.clone();
                let weather = city.weather.then(|| {
                    forecasts
                        .iter()
                        .find(|w| w.id == city.id)
                        .cloned()
                        .unwrap_or_else(|| WeatherState {
                            id: city.id.clone(),
                            location: city.place.name.clone(),
                            home: city.id == HOME,
                            timezone: city.place.timezone.clone(),
                            latitude: city.place.latitude,
                            longitude: city.place.longitude,
                            ..Default::default()
                        })
                });
                Location {
                    id: city.id.clone(),
                    clock,
                    home: city.id == HOME,
                    has_coordinates: city.has_coordinates,
                    latitude: city.place.latitude,
                    longitude: city.place.longitude,
                    has_weather: city.weather,
                    weather,
                    place: city.has_coordinates.then(|| city.place.clone()),
                    removable: city.id != HOME,
                    ..Default::default()
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn durable_import_mutations_and_protected_home() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("locations.json");
        let first = Catalog::load_or_import(&path, &ActivityConfig::default())
            .await
            .unwrap();
        assert_eq!(first.cities.len(), 1);
        assert!(first.remove(HOME, 1).is_err());
        let mut place = home_place();
        place.name = "Haarlem".into();
        place.latitude = 52.387;
        place.longitude = 4.646;
        let (next, id) = first.add(place, 1).unwrap();
        assert_eq!(next.cities.len(), 2);
        save_json_atomic(&path, &next).await.unwrap();
        let loaded = Catalog::load_or_import(&path, &ActivityConfig::default())
            .await
            .unwrap();
        assert_eq!(loaded.revision, 2);
        assert!(loaded.remove(&id, 1).is_err());
        let removed = loaded.remove(&id, 2).unwrap();
        save_json_atomic(&path, &removed).await.unwrap();
        assert_eq!(
            Catalog::load_or_import(&path, &ActivityConfig::default())
                .await
                .unwrap()
                .cities
                .len(),
            1
        );
        std::fs::write(&path, b"broken").unwrap();
        assert!(
            Catalog::load_or_import(&path, &ActivityConfig::default())
                .await
                .is_err()
        );
    }
    #[tokio::test]
    async fn home_is_the_catalog_row_not_a_fixed_city() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("locations.json");
        let mut catalog = Catalog::seed(&ActivityConfig::default());
        catalog.cities[0].place = Place {
            name: "Dublin".into(),
            country: "Ireland".into(),
            region: String::new(),
            timezone: "Europe/Dublin".into(),
            latitude: 53.35,
            longitude: -6.26,
        };
        save_json_atomic(&path, &catalog).await.unwrap();
        let loaded = Catalog::load_or_import(&path, &ActivityConfig::default())
            .await
            .unwrap();
        assert_eq!(loaded.cities[0].place.name, "Dublin");
        for broken in ["weather", "coordinates", "missing"] {
            let mut next = loaded.clone();
            match broken {
                "weather" => next.cities[0].weather = false,
                "coordinates" => next.cities[0].has_coordinates = false,
                _ => next.cities[0].id = "city:9".into(),
            }
            save_json_atomic(&path, &next).await.unwrap();
            assert!(
                Catalog::load_or_import(&path, &ActivityConfig::default())
                    .await
                    .is_err(),
                "{broken}"
            );
        }
        // Being at Home follows the catalog's Home, not Amsterdam.
        let instant = chrono::Utc::now();
        let mut rows = loaded.project(&[], instant);
        resolve_current(
            &mut rows,
            &automatic("Europe/Dublin", 53.34, -6.27, None),
            instant,
        );
        assert_eq!(current(&rows).id, HOME);
        resolve_current(
            &mut rows,
            &automatic("Europe/Amsterdam", 52.37, 4.9, None),
            instant,
        );
        assert_eq!(current(&rows).id, CURRENT);
    }
    use super::super::locations::{CURRENT, resolve_current};
    use crate::model::{AcceptedLocation, LocationControl, LocationSource, TimezoneState};

    fn automatic(
        timezone: &str,
        latitude: f64,
        longitude: f64,
        accuracy: Option<f64>,
    ) -> TimezoneState {
        TimezoneState {
            accepted_location: Some(AcceptedLocation {
                timezone: timezone.into(),
                latitude,
                longitude,
                verified_at: 1_766_400_000.0,
                source: LocationSource::Ip,
                accuracy_meters: accuracy,
            }),
            location_control: Some(LocationControl {
                available: true,
                revision: 2,
                manual: false,
                paused: false,
                uncertain: false,
                effective_place: None,
                operation_id: None,
                operation_status: None,
            }),
            ..Default::default()
        }
    }
    fn manual(place: &Place) -> TimezoneState {
        let mut local = automatic(&place.timezone, place.latitude, place.longitude, None);
        local.accepted_location.as_mut().unwrap().source = LocationSource::Manual;
        let control = local.location_control.as_mut().unwrap();
        control.manual = true;
        control.effective_place = Some(place.clone());
        local
    }
    fn current(rows: &[Location]) -> &Location {
        let mut marked = rows.iter().filter(|row| row.current);
        let row = marked.next().expect("a current row");
        assert!(marked.next().is_none(), "exactly one current row");
        row
    }
    fn place(name: &str, timezone: &str, latitude: f64, longitude: f64) -> Place {
        Place {
            name: name.into(),
            country: String::new(),
            region: String::new(),
            timezone: timezone.into(),
            latitude,
            longitude,
        }
    }

    #[test]
    fn current_location_resolves_to_a_saved_city_or_one_current_row() {
        let dublin = place("Dublin", "Europe/Dublin", 53.3498, -6.2603);
        let (catalog, dublin_id) = Catalog::seed(&ActivityConfig::default())
            .add(dublin.clone(), 1)
            .unwrap();
        let (catalog, taipei_id) = catalog
            .add(place("Taipei", "Asia/Taipei", 25.033, 121.5654), 2)
            .unwrap();
        let instant = chrono::Utc::now();
        let forecast = WeatherState {
            id: dublin_id.clone(),
            available: true,
            temperature_c: 9.0,
            ..Default::default()
        };
        let mut rows = catalog.project(&[forecast], instant);
        let count = rows.len();
        // A 26 km IP estimate 20 km from Dublin is Dublin, with its weather:
        // one row, not a second unnamed "Dublin" beside the saved one.
        let estimate = automatic("Europe/Dublin", 53.45, -6.5, Some(26_000.0));
        for _ in 0..2 {
            resolve_current(&mut rows, &estimate, instant);
            let row = current(&rows);
            assert_eq!(row.id, dublin_id);
            assert_eq!(row.weather.as_ref().unwrap().temperature_c, 9.0);
            assert_eq!(row.location_mode.as_deref(), Some("automatic"));
            assert_eq!(row.location_source, Some(LocationSource::Ip));
            assert_eq!(row.accuracy_meters, Some(26_000.0));
            assert_eq!(row.verified_unix_ms, Some(1_766_400_000_000));
            assert_eq!(rows.len(), count);
        }
        // Too far for the reported accuracy: an honest estimate, not a city
        // name derived from the timezone (Cork is not Dublin).
        resolve_current(
            &mut rows,
            &automatic("Europe/Dublin", 51.8985, -8.4756, Some(5_000.0)),
            instant,
        );
        let row = current(&rows);
        assert_eq!(row.id, CURRENT);
        assert_eq!(row.clock.label, "Current location");
        assert!(row.has_coordinates && !row.has_weather);
        assert_eq!(rows.len(), count + 1);
        // Even a huge accuracy is capped at 150 km.
        resolve_current(
            &mut rows,
            &automatic("Europe/Dublin", 51.8985, -8.4756, Some(500_000.0)),
            instant,
        );
        assert_eq!(current(&rows).id, CURRENT);
        // A saved city in another zone never matches, however close.
        resolve_current(
            &mut rows,
            &automatic("Europe/London", 54.6, -5.93, Some(200_000.0)),
            instant,
        );
        assert_eq!(current(&rows).id, CURRENT);
        // Manual pins mark the saved row; replacing them never appends.
        for _ in 0..2 {
            resolve_current(&mut rows, &manual(&dublin), instant);
            let row = current(&rows);
            assert_eq!(row.id, dublin_id);
            assert_eq!(row.location_mode.as_deref(), Some("manual"));
            assert_eq!(rows.len(), count);
        }
        let rotterdam = place("Rotterdam", "Europe/Amsterdam", 51.9244, 4.4777);
        resolve_current(&mut rows, &manual(&rotterdam), instant);
        let row = current(&rows);
        assert_eq!(row.id, CURRENT);
        assert_eq!(row.clock.label, "Rotterdam");
        assert_eq!(row.place.as_ref().unwrap(), &rotterdam);
        // At home, Home is the current row.
        resolve_current(
            &mut rows,
            &automatic("Europe/Amsterdam", 52.37, 4.89, None),
            instant,
        );
        let row = current(&rows);
        assert!(row.home);
        assert_eq!(rows.len(), count);
        // The previous role's metadata does not linger on other rows.
        let taipei = rows.iter().find(|row| row.id == taipei_id).unwrap();
        assert!(taipei.location_mode.is_none() && taipei.verified_unix_ms.is_none());
    }
    #[test]
    fn unknown_or_invalid_location_never_creates_a_blank_current() {
        let catalog = Catalog::seed(&ActivityConfig::default());
        let instant = chrono::Utc::now();
        for system_zone in ["", "Europe/Amsterdam", "Asia/Taipei"] {
            let mut rows = catalog.project(&[], instant);
            let mut local = TimezoneState {
                available: true,
                timezone: system_zone.into(),
                ..Default::default()
            };
            resolve_current(&mut rows, &local, instant);
            assert_eq!(rows.len(), 1);
            local = automatic("Invalid/Zone", 0.0, 0.0, None);
            resolve_current(&mut rows, &local, instant);
            local = automatic("Europe/Dublin", 91.0, 0.0, None);
            resolve_current(&mut rows, &local, instant);
            assert_eq!(rows.len(), 1);
            assert!(rows.iter().all(|r| !r.current));
        }
    }
}
#[cfg(test)]
mod current_weather_tests {
    use super::super::locations::{
        CURRENT, attach_current_weather, current_forecast, resolve_current,
    };
    use super::*;
    use crate::model::{AcceptedLocation, LocationSource, TimezoneState};

    #[test]
    fn an_unsaved_current_location_gets_its_own_rounded_forecast() {
        let catalog = Catalog::seed(&ActivityConfig::default());
        let instant = chrono::Utc::now();
        let local = TimezoneState {
            accepted_location: Some(AcceptedLocation {
                timezone: "Europe/Dublin".into(),
                latitude: 51.89853,
                longitude: -8.47561,
                verified_at: 1.0,
                source: LocationSource::Ip,
                accuracy_meters: Some(26_000.0),
            }),
            ..Default::default()
        };
        let mut rows = catalog.project(&[], instant);
        resolve_current(&mut rows, &local, instant);
        let config = current_forecast(&rows).unwrap();
        assert_eq!(config.id, CURRENT);
        assert_eq!((config.latitude, config.longitude), (51.9, -8.48));
        assert_eq!(config.timezone, "Europe/Dublin");
        assert!(!config.home);
        // Until fetched, the row says it has weather and shows it unavailable.
        attach_current_weather(&mut rows, &[]);
        let row = rows.iter().find(|row| row.current).unwrap();
        assert!(row.has_weather && !row.weather.as_ref().unwrap().available);
        // A forecast for an earlier current place is not this one's.
        let stale = WeatherState {
            id: CURRENT.into(),
            available: true,
            latitude: 53.35,
            longitude: -6.26,
            ..Default::default()
        };
        let fresh = WeatherState {
            latitude: 51.9,
            longitude: -8.48,
            temperature_c: 11.0,
            ..stale.clone()
        };
        attach_current_weather(&mut rows, std::slice::from_ref(&stale));
        assert!(
            !rows
                .iter()
                .find(|r| r.current)
                .unwrap()
                .weather
                .as_ref()
                .unwrap()
                .available
        );
        attach_current_weather(&mut rows, &[stale, fresh]);
        let weather = rows
            .iter()
            .find(|r| r.current)
            .unwrap()
            .weather
            .clone()
            .unwrap();
        assert_eq!(weather.temperature_c, 11.0);
        // At home the saved row already has its forecast: nothing extra.
        let mut rows = catalog.project(&[], instant);
        let mut home = local.clone();
        let fix = home.accepted_location.as_mut().unwrap();
        (fix.timezone, fix.latitude, fix.longitude) = ("Europe/Amsterdam".into(), 52.37, 4.9);
        resolve_current(&mut rows, &home, instant);
        assert!(current_forecast(&rows).is_none());
    }
}
