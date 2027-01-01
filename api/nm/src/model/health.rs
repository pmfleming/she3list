//! A change of state that NetworkManager told a reason for.
use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use super::TypedReason;
use crate::words::words;

words! {
    /// What changed. The stream has an event of each name.
    HealthSubject {
        Device = "device",
        Connection = "connection",
        Vpn = "vpn",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HealthTransitionKind {
    Informational,
    Progress,
    Success,
    ExpectedLifecycle,
    Failure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HealthSeverity {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetworkHealthEvent {
    pub subject: HealthSubject,
    pub state: u32,
    /// A word of [`DeviceState`](super::DeviceState),
    /// [`ActiveState`](super::ActiveState) or [`VpnState`](super::VpnState), as the
    /// subject says.
    pub state_name: Cow<'static, str>,
    pub previous_state: Option<u32>,
    pub previous_state_name: Option<Cow<'static, str>>,
    pub reason: TypedReason,
    /// True when the transition was explicitly requested rather than a failure.
    pub user_requested: bool,
    /// True when the transition was neither requested nor an ordinary step.
    pub unexpected: bool,
    pub transition_kind: HealthTransitionKind,
    /// Tell the person. False for a failure that this connection to the daemon caused by a
    /// connect of its own, or was told less than three seconds ago.
    pub notification_recommended: bool,
    pub severity: HealthSeverity,
    /// Ready-to-render summary for unexpected transitions. Frontends should
    /// prefer this over translating NetworkManager's numeric state themselves.
    pub message: Option<String>,
    /// What may help, most promising first: `retry`, `try-alternate-band`,
    /// `restart-access-point`, `check-credentials`, `move-closer`, `enable-wifi`,
    /// `check-firmware`, `refresh-networks`.
    pub suggested_actions: Vec<Cow<'static, str>>,
    pub device_path: Option<String>,
    pub device_iface: Option<String>,
    pub device_type: Option<u32>,
    pub active_connection_path: Option<String>,
    pub profile_path: Option<String>,
    pub id: Option<String>,
    pub uuid: Option<String>,
    pub connection_type: Option<String>,
    pub at_ms: u64,
}
