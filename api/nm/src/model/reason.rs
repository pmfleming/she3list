//! Stable frontend names and categories for NetworkManager's numeric reason
//! codes. NetworkManager keeps the numbers stable, so clients get a typed name
//! and a coarse category instead of parsing rendered English messages.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::words::words;

words! {
    ReasonCategory {
        /// No failure: an ordinary or successful transition.
        None = "none",
        /// The user or a client explicitly requested the transition.
        UserRequested = "user-requested",
        /// Wrong, missing, or rejected credentials.
        Authentication = "authentication",
        /// The saved profile is invalid or incompatible with the device.
        Configuration = "configuration",
        /// Radio, firmware, driver, or hardware availability.
        Hardware = "hardware",
        /// Physical link/carrier availability.
        Carrier = "carrier",
        /// DHCP, autoip, or address assignment.
        AddressAssignment = "address-assignment",
        /// Shared-connection, PPP, modem, or plugin-specific service failures.
        Service = "service",
        /// Another connection, device, or dependency went away.
        Dependency = "dependency",
        /// The device or profile was removed, or NetworkManager slept.
        Lifecycle = "lifecycle",
        /// NetworkManager reported a reason this build does not name.
        Unknown = "unknown",
    }
}

/// Stable name and category for one NetworkManager reason code.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct TypedReason {
    pub code: u32,
    /// The name that NetworkManager gives it, in lower case with dashes; `unknown` for a
    /// number that this daemon does not name.
    pub name: Cow<'static, str>,
    pub category: ReasonCategory,
}
