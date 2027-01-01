//! The words in the `status` field of a result.
use crate::words::words;

words! {
    /// A connect that ended.
    ConnectStatus { Connected = "connected", Error = "error" }

    /// One access point that was tried.
    AttemptStatus { Connected = "connected", Failed = "failed" }

    /// `wifi.disconnect` and `vpn.disconnect`. `noop`: nothing was connected.
    DisconnectStatus { Disconnected = "disconnected", Noop = "noop" }

    ActivateStatus { Activating = "activating", Activated = "activated" }

    DeactivateStatus { Deactivated = "deactivated" }

    VpnConnectStatus { Connected = "connected" }

    HotspotStartStatus { Started = "started" }

    /// `noop`: no hotspot was running.
    HotspotStopStatus { Stopped = "stopped", Noop = "noop" }

    ShareStatus { Ok = "ok", Unavailable = "unavailable" }

    BandSelectionStatus { Selected = "selected", Unchanged = "unchanged" }
}
