//! `activity-daemon`: the agenda, places and their weather, and the time zone. Each subject has
//! a table of its own, and here is what they have in common.
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::{
    ExecutionMode, MethodPolicy, Sensitivity,
    api::{Daemon, Watch},
    socket::{Never, Opening},
};

pub mod agenda;
pub mod calendar;
pub mod examples;
pub mod location;
pub mod sky;
pub mod weather;

use crate::published::Published;
use calendar::ActivityEvent;
use location::{Location, WorldClockState};
use sky::{LunarPhase, SubsolarPoint};
use weather::WeatherState;

/// `activity-daemon` as a type: a connection to it takes its own methods and no others.
#[derive(Debug, Clone, Copy)]
pub struct ActivityDaemon;

impl Daemon for ActivityDaemon {
    const OPENING: Opening = crate::OPENING;
    const SOCKET: &'static str = "activity-daemon";
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ActivityState {
    pub available: bool,
    pub syncing: bool,
    pub event_count: u32,
    pub incomplete_todo_count: u32,
    /// `None` while the agenda cannot be read, or the time zone is not known.
    pub agenda: Option<agenda::CatalogInfo>,
    pub next_event: Option<ActivityEvent>,
    pub sources: Vec<ActivitySourceState>,
    pub world_clocks: Vec<WorldClockState>,
    pub locations: Vec<Location>,
    pub location_catalog: Option<location::CatalogInfo>,
    pub lunar: Option<LunarPhase>,
    pub subsolar: Option<SubsolarPoint>,
    pub weather: WeatherState,
    pub weather_locations: Vec<WeatherState>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ActivitySourceState {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub available: bool,
    pub item_count: u32,
    pub error: Option<String>,
}

/// The state of every stream, read at one moment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActivitySnapshot {
    pub activity: Published<ActivityState>,
    pub timezone: Published<location::TimezoneState>,
}

const READ: MethodPolicy =
    MethodPolicy::new(ExecutionMode::Read, Sensitivity::SensitiveRead, "activity");
/// As much as all its streams may say, so that it never says less than they do.
const SNAPSHOT: MethodPolicy = MethodPolicy {
    result_bytes: ActivityChanged::MOST_EVENT as usize
        + location::TimezoneChanged::MOST_EVENT as usize,
    ..READ
};
const EFFECT: MethodPolicy =
    MethodPolicy::new(ExecutionMode::Effect, Sensitivity::Effect, "activity");

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [ActivityDaemon];
    table: 5;
    methods {
        /// For who wants to look once. Who watches a stream gets its state from there.
        Snapshot {
            name: "activity.snapshot", params: (), result: ActivitySnapshot,
            handler: snapshot, policy: SNAPSHOT, example: (),
            result_example: examples::snapshot(),
        }
        /// Asks the calendars and the weather again. The answer is the state before they are
        /// done, which [`ActivityState::syncing`] says.
        Refresh {
            name: "activity.refresh", params: (), result: ActivityState, refuses: Never,
            handler: refresh, policy: EFFECT, example: (), result_example: examples::activity(),
        }
    }
    streams {
        ActivityChanged {
            name: "activity.changed", state: Published<ActivityState>, handler: activity_changed,
            example: Published::example(examples::activity()),
        }
    }
}
