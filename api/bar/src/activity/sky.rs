//! The moon and the sun, as computed by the daemon. Approximate, for display only.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LunarPhaseName {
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
pub struct LunarPhase {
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
pub struct SolarNoon {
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
pub struct SubsolarPoint {
    pub latitude: f64,
    pub longitude: f64,
    pub evaluated_unix_ms: i64,
    pub approximate: bool,
    pub method: String,
}
