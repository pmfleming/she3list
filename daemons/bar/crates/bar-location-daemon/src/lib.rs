//! Session-independent system timezone authority; never changes UTC/NTP.
//!
//! [`run`] is the whole daemon. `main.rs` reads the arguments and sets up logging.
mod location;
use bar_location_api as location_place;

pub use location::run;
