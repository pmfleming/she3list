//! Approximate, timestamped metadata; no ephemeris accuracy is implied.
use chrono::{DateTime, Datelike, Offset, Timelike, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

const DAY_MS: i64 = 86_400_000;
const SYNODIC_DAYS: f64 = 29.530_588_853;
const NEW_MOON_MS: i64 = 947_182_440_000; // 2000-01-06 18:14 UTC

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum LunarPhaseName {
    NewMoon,
    WaxingCrescent,
    FirstQuarter,
    WaxingGibbous,
    FullMoon,
    WaningGibbous,
    LastQuarter,
    WaningCrescent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct LunarPhase {
    pub phase: LunarPhaseName,
    pub fraction: f64,
    pub illumination_percent: u8,
    pub age_days: f64,
    pub evaluated_unix_ms: i64,
    pub approximate: bool,
    pub method: String,
    pub time_basis: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct SolarNoon {
    pub unix_ms: i64,
    pub evaluated_unix_ms: i64,
    pub local_date: String,
    pub timezone: String,
    pub utc_offset_seconds: i32,
    pub approximate: bool,
    pub method: String,
}

/// The point on Earth where the sun is overhead; the map shades night from it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct SubsolarPoint {
    pub latitude: f64,
    pub longitude: f64,
    pub evaluated_unix_ms: i64,
    pub approximate: bool,
    pub method: String,
}

fn timestamp(value: i64) -> Option<DateTime<Utc>> {
    let time = DateTime::from_timestamp_millis(value)?;
    (1..=9999).contains(&time.year()).then_some(time)
}

pub(crate) fn lunar(now: i64) -> Option<LunarPhase> {
    timestamp(now)?;
    let days = (now - NEW_MOON_MS) as f64 / DAY_MS as f64;
    let age_days = days.rem_euclid(SYNODIC_DAYS);
    let fraction = age_days / SYNODIC_DAYS;
    let phase = [
        LunarPhaseName::NewMoon,
        LunarPhaseName::WaxingCrescent,
        LunarPhaseName::FirstQuarter,
        LunarPhaseName::WaxingGibbous,
        LunarPhaseName::FullMoon,
        LunarPhaseName::WaningGibbous,
        LunarPhaseName::LastQuarter,
        LunarPhaseName::WaningCrescent,
    ][(fraction * 8.0).round() as usize % 8];
    Some(LunarPhase {
        phase,
        fraction,
        age_days,
        illumination_percent: ((1.0 - (std::f64::consts::TAU * fraction).cos()) * 50.0).round()
            as u8,
        evaluated_unix_ms: now,
        approximate: true,
        method: "mean-synodic-month".into(),
        time_basis: "utc".into(),
    })
}

// NOAA fractional-year series: declination and equation of time to within a
// few arc-minutes, which is far below what a panel-sized map or label shows.
fn declination_and_equation_of_time(time: DateTime<Utc>) -> (f64, f64) {
    use std::f64::consts::TAU;
    let hours = f64::from(time.num_seconds_from_midnight()) / 3600.0;
    let year_days = if time.date_naive().leap_year() {
        366.0
    } else {
        365.0
    };
    let gamma = TAU / year_days * (f64::from(time.ordinal0()) + (hours - 12.0) / 24.0);
    let (s1, c1) = gamma.sin_cos();
    let (s2, c2) = (2.0 * gamma).sin_cos();
    let (s3, c3) = (3.0 * gamma).sin_cos();
    let declination = 0.006_918 - 0.399_912 * c1 + 0.070_257 * s1 - 0.006_758 * c2 + 0.000_907 * s2
        - 0.002_697 * c3
        + 0.001_48 * s3;
    let minutes =
        229.18 * (0.000_075 + 0.001_868 * c1 - 0.032_077 * s1 - 0.014_615 * c2 - 0.040_849 * s2);
    (declination.to_degrees(), minutes)
}

/// Short decimals survive a JSON round trip exactly; long ones may not.
pub(crate) fn rounded(value: f64, places: i32) -> f64 {
    let scale = 10_f64.powi(places);
    (value * scale).round() / scale
}

pub(crate) fn subsolar(now: i64) -> Option<SubsolarPoint> {
    let time = timestamp(now)?;
    let (declination, equation_of_time) = declination_and_equation_of_time(time);
    let hours = f64::from(time.num_seconds_from_midnight()) / 3600.0;
    let longitude =
        (-15.0 * (hours - 12.0 + equation_of_time / 60.0) + 180.0).rem_euclid(360.0) - 180.0;
    Some(SubsolarPoint {
        latitude: rounded(declination, 2),
        longitude: rounded(longitude, 2),
        evaluated_unix_ms: now,
        approximate: true,
        method: "noaa-fractional-year".into(),
    })
}

/// Sun altitude in degrees above the horizon, and today's highest altitude.
pub(crate) fn sun_altitude(latitude: f64, longitude: f64, now: i64) -> Option<(f64, f64)> {
    if !latitude.is_finite() || !longitude.is_finite() || latitude.abs() > 90.0 {
        return None;
    }
    let sun = subsolar(now)?;
    let (lat, decl) = (latitude.to_radians(), sun.latitude.to_radians());
    let hour_angle = (longitude - sun.longitude).to_radians();
    let altitude = (lat.sin() * decl.sin() + lat.cos() * decl.cos() * hour_angle.cos())
        .clamp(-1.0, 1.0)
        .asin()
        .to_degrees();
    Some((altitude, 90.0 - (latitude - sun.latitude).abs()))
}

/// Sunrise and sunset (Unix ms) on a local date, from coordinates alone, for
/// when no forecast provider answers. NOAA's simplified equations, accurate
/// to a few minutes; `None` in polar day or night.
pub(crate) fn sun_times(
    latitude: f64,
    longitude: f64,
    date: chrono::NaiveDate,
    zone: Tz,
) -> Option<(i64, i64)> {
    use chrono::TimeZone;
    if !latitude.is_finite() || !longitude.is_finite() || latitude.abs() > 90.0 {
        return None;
    }
    let noon = zone
        .from_local_datetime(&date.and_hms_opt(12, 0, 0)?)
        .earliest()?
        .with_timezone(&Utc);
    let (declination, equation_of_time) = declination_and_equation_of_time(noon);
    let (lat, decl) = (latitude.to_radians(), declination.to_radians());
    // 90.833 degrees: the disc's upper limb, refracted, touches the horizon.
    let cos_hour_angle =
        90.833_f64.to_radians().cos() / (lat.cos() * decl.cos()) - lat.tan() * decl.tan();
    if !(-1.0..=1.0).contains(&cos_hour_angle) {
        return None;
    }
    let hour_angle = cos_hour_angle.acos().to_degrees();
    let midnight = noon
        .date_naive()
        .and_hms_opt(0, 0, 0)?
        .and_utc()
        .timestamp_millis();
    let at = |minutes: f64| midnight + (minutes * 60_000.0).round() as i64;
    Some((
        at(720.0 - 4.0 * (longitude + hour_angle) - equation_of_time),
        at(720.0 - 4.0 * (longitude - hour_angle) - equation_of_time),
    ))
}

pub(crate) fn solar_noon(sunrise: i64, sunset: i64, now: i64, timezone: &str) -> Option<SolarNoon> {
    let zone: Tz = timezone.parse().ok()?;
    let date = timestamp(now)?.with_timezone(&zone).date_naive();
    let duration = sunset.checked_sub(sunrise)?;
    // Missing/polar, reversed, multi-day or stale provider times are not estimates.
    if sunrise <= 0
        || !(1..=DAY_MS).contains(&duration)
        || timestamp(sunrise)?.with_timezone(&zone).date_naive() != date
        || timestamp(sunset)?.with_timezone(&zone).date_naive() != date
    {
        return None;
    }
    let unix_ms = sunrise.checked_add(duration / 2)?;
    let noon = timestamp(unix_ms)?.with_timezone(&zone);
    Some(SolarNoon {
        unix_ms,
        evaluated_unix_ms: now,
        local_date: date.to_string(),
        timezone: timezone.into(),
        utc_offset_seconds: noon.offset().fix().local_minus_utc(),
        approximate: true,
        method: "sunrise-sunset-midpoint".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::{subsolar, sun_altitude};
    use chrono::{TimeZone, Utc};

    fn at(month: u32, day: u32, hour: u32) -> i64 {
        Utc.with_ymd_and_hms(2026, month, day, hour, 0, 0)
            .unwrap()
            .timestamp_millis()
    }

    #[test]
    fn subsolar_point_tracks_season_and_time_of_day() {
        // Almanac: June solstice +23.4°, November -18.7° with the sun ~15 min fast.
        let june = subsolar(at(6, 21, 12)).unwrap();
        assert!((june.latitude - 23.44).abs() < 0.2, "{}", june.latitude);
        assert!(june.longitude.abs() < 1.0, "{}", june.longitude);
        let november = subsolar(at(11, 16, 12)).unwrap();
        assert!(
            (november.latitude + 18.7).abs() < 0.3,
            "{}",
            november.latitude
        );
        assert!(
            (november.longitude + 3.8).abs() < 0.3,
            "{}",
            november.longitude
        );
        let evening = subsolar(at(11, 16, 21)).unwrap();
        assert!(
            (evening.longitude + 138.8).abs() < 0.3,
            "{}",
            evening.longitude
        );
        let late = subsolar(at(11, 16, 0)).unwrap();
        assert!(
            (-180.0..180.0).contains(&late.longitude),
            "{}",
            late.longitude
        );
        assert!(subsolar(i64::MAX).is_none());
    }

    #[test]
    fn altitude_peaks_at_noon_and_rejects_invalid_coordinates() {
        let (noon, peak) = sun_altitude(0.0, 0.0, at(3, 20, 12)).unwrap();
        // The equation of time puts the sun ~1.9° off the meridian at 12:00 UTC.
        assert!(noon > 87.5 && peak > 89.0, "{noon} {peak}");
        let (midnight, _) = sun_altitude(0.0, 0.0, at(3, 20, 0)).unwrap();
        assert!(midnight < -87.5, "{midnight}");
        let (_, amsterdam) = sun_altitude(52.37, 4.9, at(11, 16, 12)).unwrap();
        assert!((amsterdam - 18.9).abs() < 0.3, "{amsterdam}");
        assert!(sun_altitude(f64::NAN, 0.0, at(3, 20, 12)).is_none());
        assert!(sun_altitude(91.0, 0.0, at(3, 20, 12)).is_none());
    }
}
