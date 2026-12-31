//! The methods and streams as a list, with a sentence on each, for callers that are not
//! Rust and for the documents.
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::{methods::Method, params::ParameterKind, words::words};

/// What the list says of a method beside its name, response key and stream.
#[derive(Debug, Clone, Copy)]
pub struct MethodText {
    pub parameters: ParameterKind,
    /// JSON, with the keys in the order to read them in.
    pub params_example: &'static str,
    pub description: &'static str,
}

pub fn text(method: Method) -> MethodText {
    let (parameters, params_example, description) = match method {
        Method::WifiStatus => (
            ParameterKind::Empty,
            "{}",
            "Authoritative Wi-Fi status with available and atomic _publication epoch/revision; unavailable is not inactive.",
        ),
        Method::WifiSetEnabled => (
            ParameterKind::Enabled,
            r#"{"enabled":true}"#,
            "Enables or disables the NetworkManager Wi-Fi radio.",
        ),
        Method::RadioSetWwanEnabled => (
            ParameterKind::Enabled,
            r#"{"enabled":true}"#,
            "Enables or disables NetworkManager mobile-data radios.",
        ),
        Method::RadioSetAirplaneMode => (
            ParameterKind::Enabled,
            r#"{"enabled":true}"#,
            "Disables or restores NetworkManager Wi-Fi and mobile-data radios.",
        ),
        Method::NetworkConnectivity => (
            ParameterKind::Empty,
            "{}",
            "NetworkManager connectivity and captive-portal state.",
        ),
        Method::NetworkPortalPrepare => (
            ParameterKind::PortalPrepare,
            r#"{"mode":"manual","fallback":false}"#,
            "Prepare a short-lived portal launch intent for the current primary connection; never opens a browser.",
        ),
        Method::NetworkPortalClaim => (
            ParameterKind::PortalClaim,
            r#"{"launch_id":"opaque-launch-id"}"#,
            "Revalidate and claim a portal intent exactly once before frontend browser execution.",
        ),
        Method::NetworkPortalComplete => (
            ParameterKind::PortalComplete,
            r#"{"launch_id":"opaque-launch-id","outcome":"opened"}"#,
            "Acknowledge frontend execution as opened, failed (no effect), or uncertain; never retries an automatic launch.",
        ),
        Method::NetworkInventory => (
            ParameterKind::Empty,
            "{}",
            "Devices, saved profiles, and active connections across NetworkManager connection types.",
        ),
        Method::NetworkDevices => (
            ParameterKind::Empty,
            "{}",
            "All NetworkManager devices with type, state, reason, and availability details.",
        ),
        Method::NetworkConnections => (
            ParameterKind::Empty,
            "{}",
            "All saved NetworkManager profiles of every connection type with availability and activation state.",
        ),
        Method::NetworkState => (
            ParameterKind::Empty,
            "{}",
            "Overall NetworkManager state, radios, connectivity, and primary/activating connection identity.",
        ),
        Method::NetworkActivateProfile => (
            ParameterKind::ActivateProfile,
            r#"{"uuid":"0f6c...","path":null,"device":null}"#,
            "Activates one saved profile of any connection type on a compatible device.",
        ),
        Method::NetworkDeactivate => (
            ParameterKind::Deactivate,
            r#"{"path":"/org/freedesktop/NetworkManager/ActiveConnection/1","uuid":null}"#,
            "Deactivates one active connection by active-connection path or profile UUID.",
        ),
        Method::NetworkStatisticsWatch => (
            ParameterKind::StatisticsWatch,
            r#"{"device":"wlan0","interval_ms":1000}"#,
            "Starts an owner-scoped device transfer-counter watch and returns its request id.",
        ),
        Method::HotspotCapabilities => (
            ParameterKind::Empty,
            "{}",
            "Reports whether a Wi-Fi hotspot can be started, and why not when it cannot.",
        ),
        Method::HotspotStatus => (
            ParameterKind::Empty,
            "{}",
            "Reports the running Wi-Fi hotspot, if any.",
        ),
        Method::HotspotStart => (
            ParameterKind::HotspotStart,
            r#"{"ssid":null,"passphrase":null,"security":"wpa-psk","band":"auto","channel":null,"hidden":false,"device":null}"#,
            "Starts a volatile Wi-Fi hotspot and returns a cancellable request id.",
        ),
        Method::HotspotStop => (
            ParameterKind::Empty,
            "{}",
            "Stops the running Wi-Fi hotspot and removes its volatile profile.",
        ),
        Method::VpnList => (
            ParameterKind::Empty,
            "{}",
            "Saved VPN and WireGuard profiles with plugin, secret, and activation details.",
        ),
        Method::VpnStatus => (
            ParameterKind::Empty,
            "{}",
            "Active VPN and WireGuard connections with plugin state, banner, and duration.",
        ),
        Method::VpnConnect => (
            ParameterKind::VpnConnect,
            r#"{"uuid":"0a1c...","path":null,"timeout":45}"#,
            "Activates a saved VPN or WireGuard profile and returns a cancellable request id.",
        ),
        Method::VpnDisconnect => (
            ParameterKind::VpnSelect,
            r#"{"uuid":null,"path":null}"#,
            "Deactivates one active VPN or WireGuard connection, or the only active one.",
        ),
        Method::WifiQrParse => (
            ParameterKind::QrPayload,
            r#"{"payload":"WIFI:T:WPA;S:Example;P:...;;"}"#,
            "Validates a scanned Wi-Fi QR payload without logging it or echoing its secret.",
        ),
        Method::WifiQrRender => (
            ParameterKind::QrPayload,
            r#"{"payload":"WIFI:T:nopass;S:Guest;;"}"#,
            "Explicitly renders a validated Wi-Fi payload in memory; response contains credentials.",
        ),
        Method::WifiQrConnect => (
            ParameterKind::QrConnect,
            r#"{"payload":"WIFI:T:WPA;S:Example;P:...;;","ifname":null}"#,
            "Connects to the network in a scanned Wi-Fi QR payload and returns a connect request id.",
        ),
        Method::WifiNetworks => (
            ParameterKind::Networks,
            r#"{"cached":false,"refresh_cache":false,"refresh_timeout":20}"#,
            "Visible networks enriched with saved-profile, capability, and snapshot freshness details; optionally emits local change deltas.",
        ),
        Method::WifiBandStatus => (
            ParameterKind::BandStatus,
            r#"{"path":"/org/freedesktop/NetworkManager/Settings/1"}"#,
            "Reports the active, selected, and available bands for an active Wi-Fi profile.",
        ),
        Method::WifiBandSet => (
            ParameterKind::BandSet,
            r#"{"path":"/org/freedesktop/NetworkManager/Settings/1","band":"5"}"#,
            "Transactionally changes an active Wi-Fi profile band and returns a request id.",
        ),
        Method::WifiSaved => (
            ParameterKind::Empty,
            "{}",
            "All saved Wi-Fi NetworkManager profiles.",
        ),
        Method::WifiScan => (
            ParameterKind::Scan,
            r#"{"timeout":20,"strict":false,"cache":false,"ifname":null,"ssids":[]}"#,
            "Starts an event-driven scan and returns its request id.",
        ),
        Method::WifiConnectTarget => (
            ParameterKind::ConnectTarget,
            r#"{"key":"ssid-hex:4578616d706c65|security:personal|ifname:776c616e30","password":null,"enterprise_identity":null,"enterprise":null,"wep_key_type":null}"#,
            "Starts an event-driven Wi-Fi connection by opaque network key and returns its request id; legacy target requests remain accepted.",
        ),
        Method::WifiDisconnect => (
            ParameterKind::Empty,
            "{}",
            "Disconnects the active Wi-Fi connection.",
        ),
        Method::WifiProfileOperation => (
            ParameterKind::ProfileOperation,
            r#"{"operation":"set-casting","path":"/org/freedesktop/NetworkManager/Settings/1","enabled":true}"#,
            "Mutates or builds a share payload for one saved Wi-Fi profile.",
        ),
        Method::WifiSecretCapabilities => (
            ParameterKind::SecretCapabilities,
            "{}",
            "Reports SecretAgent and NetworkManager credential storage capabilities.",
        ),
        Method::WifiSecretProvide => (
            ParameterKind::SecretProvide,
            r#"{"request_id":"...","values":{"psk":"..."},"save":false,"cancel":false}"#,
            "Answers a pending SecretAgent request.",
        ),
        Method::DiscoveryServices => (
            ParameterKind::DiscoveryServices,
            r#"{"service_type":"_googlecast._tcp","name":null,"interface_index":null,"family":"any"}"#,
            "Browses or resolves one local DNS-SD service type through systemd-resolved.",
        ),
        Method::OperationStatus => (
            ParameterKind::RequestStatus,
            r#"{"request_id":"connect-1"}"#,
            "Reports whether an owner-scoped operation is running and replays a cached Wi-Fi connect terminal event when available.",
        ),
        Method::DaemonLogs => (
            ParameterKind::Logs,
            r#"{"since_ms":null,"level":"debug","contains":null,"after":null,"before":null,"limit":100}"#,
            "Reads one page of the log that this daemon keeps: the newest records, or those before or after one of them.",
        ),
    };
    MethodText {
        parameters,
        params_example,
        description,
    }
}

pub(crate) fn example<P: DeserializeOwned>(method: Method) -> P {
    serde_json::from_str(text(method).params_example).expect("an example that can be read")
}

pub(crate) fn entry(method: Method) -> Value {
    let text = text(method);
    json!({
        "parameters": text.parameters,
        "params_example": serde_json::from_str::<Value>(text.params_example).expect("JSON"),
        "response_key": method.response_key(),
        "stream": method.stream(),
        "description": text.description,
    })
}

words! {
    Stream {
        WifiStatus = "wifi.status",
        NetworkConnectivity = "network.connectivity",
        NetworkInventory = "network.inventory",
        NetworkStatistics = "network.statistics",
        Hotspot = "hotspot",
        Vpn = "vpn",
        NetworkHealth = "network.health",
        WifiNetworks = "wifi.networks",
        WifiScan = "wifi.scan",
        WifiConnect = "wifi.connect",
        WifiBand = "wifi.band",
        WifiSecret = "wifi.secret",
        DaemonRequest = "daemon.request",
        DaemonSubscription = "daemon.subscription",
    }

    /// When a stream speaks.
    StreamDelivery {
        /// The state at once, and again whenever it changed.
        Continuous = "continuous",
        /// The course of an operation, to the connection that started it.
        Operation = "operation",
        /// Something happened that nobody here asked for.
        External = "external",
        /// Cannot be subscribed: every connection gets it.
        Internal = "internal",
    }
}

#[derive(Debug, Clone, Copy)]
pub struct StreamSpec {
    pub stream: Stream,
    pub subscribable: bool,
    pub default: bool,
    pub delivery: StreamDelivery,
    pub events: &'static [&'static str],
    pub description: &'static str,
}

pub static STREAMS: &[StreamSpec; 14] = &[
    StreamSpec {
        stream: Stream::WifiStatus,
        subscribable: true,
        default: true,
        delivery: StreamDelivery::Continuous,
        events: &["subscribed", "changed"],
        description: "Full Wi-Fi status replacement sharing available/_publication with wifi.status reads, including unavailability.",
    },
    StreamSpec {
        stream: Stream::NetworkConnectivity,
        subscribable: true,
        default: true,
        delivery: StreamDelivery::Continuous,
        events: &["subscribed", "changed"],
        description: "Connectivity and portal state, emitted immediately and on change.",
    },
    StreamSpec {
        stream: Stream::NetworkInventory,
        subscribable: true,
        default: false,
        delivery: StreamDelivery::Continuous,
        events: &["subscribed", "changed"],
        description: "Cross-type device, profile, and active-connection inventory emitted on local NetworkManager changes.",
    },
    StreamSpec {
        stream: Stream::NetworkStatistics,
        subscribable: true,
        default: false,
        delivery: StreamDelivery::Operation,
        events: &["subscribed", "started", "sample", "failed", "cancelled"],
        description: "Device transfer counters and derived rates for a network.statistics.watch request id.",
    },
    StreamSpec {
        stream: Stream::Hotspot,
        subscribable: true,
        default: false,
        delivery: StreamDelivery::Operation,
        events: &[
            "subscribed",
            "started",
            "progress",
            "succeeded",
            "failed",
            "cancelled",
        ],
        description: "Events associated with a hotspot.start request id.",
    },
    StreamSpec {
        stream: Stream::Vpn,
        subscribable: true,
        default: false,
        delivery: StreamDelivery::Operation,
        events: &[
            "subscribed",
            "started",
            "progress",
            "succeeded",
            "failed",
            "cancelled",
        ],
        description: "VPN and WireGuard activation state and typed failure reasons for a vpn.connect request id.",
    },
    StreamSpec {
        stream: Stream::NetworkHealth,
        subscribable: true,
        default: false,
        delivery: StreamDelivery::External,
        events: &["subscribed", "device", "connection", "vpn"],
        description: "Typed device, active-connection, and VPN state transitions with NetworkManager's reason. Presentation stays with the frontend.",
    },
    StreamSpec {
        stream: Stream::WifiNetworks,
        subscribable: true,
        default: false,
        delivery: StreamDelivery::Continuous,
        events: &["subscribed", "changed"],
        description: "Added, removed, and changed visible networks emitted from local NetworkManager state without requesting scans.",
    },
    StreamSpec {
        stream: Stream::WifiScan,
        subscribable: true,
        default: true,
        delivery: StreamDelivery::Operation,
        events: &[
            "subscribed",
            "status",
            "warning",
            "snapshot",
            "complete",
            "cancelled",
            "failed",
        ],
        description: "Events associated with a wifi.scan request id.",
    },
    StreamSpec {
        stream: Stream::WifiConnect,
        subscribable: true,
        default: false,
        delivery: StreamDelivery::Operation,
        events: &[
            "subscribed",
            "started",
            "progress",
            "succeeded",
            "failed",
            "cancelled",
        ],
        description: "Events associated with a wifi.connectTarget request id.",
    },
    StreamSpec {
        stream: Stream::WifiBand,
        subscribable: true,
        default: false,
        delivery: StreamDelivery::Operation,
        events: &[
            "subscribed",
            "started",
            "progress",
            "succeeded",
            "failed",
            "cancelled",
        ],
        description: "Events associated with a transactional wifi.band.set request id.",
    },
    StreamSpec {
        stream: Stream::WifiSecret,
        subscribable: true,
        default: false,
        delivery: StreamDelivery::External,
        events: &[
            "subscribed",
            "requested",
            "cancelled",
            "delivered",
            "persistence",
        ],
        description: "SecretAgent prompt, cancellation, and NetworkManager persistence events.",
    },
    StreamSpec {
        stream: Stream::DaemonRequest,
        subscribable: false,
        default: false,
        delivery: StreamDelivery::Internal,
        events: &["cancelled"],
        description: "Internal request-cancellation acknowledgements.",
    },
    StreamSpec {
        stream: Stream::DaemonSubscription,
        subscribable: false,
        default: false,
        delivery: StreamDelivery::Internal,
        events: &["cancelled"],
        description: "Internal subscription-cancellation acknowledgements.",
    },
];

impl Stream {
    pub fn parse_subscription(value: &str) -> Option<Self> {
        Self::parse(value).filter(|stream| stream.spec().subscribable)
    }

    pub fn defaults() -> Vec<Self> {
        STREAMS
            .iter()
            .filter(|spec| spec.default)
            .map(|spec| spec.stream)
            .collect()
    }

    pub fn spec(self) -> &'static StreamSpec {
        &STREAMS[self as usize]
    }
}

/// The methods and streams as JSON, with sorted keys.
pub fn contract_registry() -> Value {
    let mut registry = json!({
        "methods": Method::ALL.iter().map(|method| method.registry_entry()).collect::<Vec<_>>(),
        "streams": STREAMS.iter().map(|spec| json!({
            "name": spec.stream,
            "subscribable": spec.subscribable,
            "default": spec.default,
            "delivery": spec.delivery,
            "events": spec.events,
            "description": spec.description,
        })).collect::<Vec<_>>(),
    });
    registry.sort_all_objects();
    registry
}

pub fn markdown_reference() -> String {
    let mut output = String::from(
        "### Method registry\n\n| Method | Parameters | Response key | Stream | Description |\n| --- | --- | --- | --- | --- |\n",
    );
    for method in Method::ALL {
        let text = text(*method);
        output.push_str(&format!(
            "| `{}` | `{}` (`{:?}`) | `{}` | `{}` | {} |\n",
            method.name(),
            text.params_example,
            text.parameters,
            method.response_key(),
            method.stream().unwrap_or("—"),
            text.description,
        ));
    }
    output.push_str(
        "\n### Stream registry\n\n| Stream | Subscribable | Default | Delivery | Events | Description |\n| --- | --- | --- | --- | --- | --- |\n",
    );
    for spec in STREAMS {
        output.push_str(&format!(
            "| `{}` | {} | {} | `{:?}` | `{}` | {} |\n",
            spec.stream,
            spec.subscribable,
            spec.default,
            spec.delivery,
            spec.events.join(", "),
            spec.description,
        ));
    }
    output
}
