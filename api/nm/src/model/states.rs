//! The words for a state or a kind. NetworkManager has numbers for them; the daemon sends
//! both. The number is the exact one, also where a word is `unknown`.
use crate::words::words;

words! {
    /// NetworkManager as a whole.
    NetworkManagerState or Unknown {
        Asleep = "asleep",
        Disconnected = "disconnected",
        Disconnecting = "disconnecting",
        Connecting = "connecting",
        ConnectedLocal = "connected-local",
        ConnectedSite = "connected-site",
        ConnectedGlobal = "connected-global",
        Unknown = "unknown",
    }

    /// A device.
    DeviceState or Unknown {
        Unmanaged = "unmanaged",
        Unavailable = "unavailable",
        Disconnected = "disconnected",
        Prepare = "prepare",
        Config = "config",
        NeedAuth = "need-auth",
        IpConfig = "ip-config",
        IpCheck = "ip-check",
        Secondaries = "secondaries",
        Activated = "activated",
        Deactivating = "deactivating",
        Failed = "failed",
        Unknown = "unknown",
    }

    /// An active connection.
    ActiveState or Unknown {
        Activating = "activating",
        Activated = "activated",
        Deactivating = "deactivating",
        Deactivated = "deactivated",
        Unknown = "unknown",
    }

    /// A VPN that a plugin runs. WireGuard has none, only an [`ActiveState`].
    VpnState or Unknown {
        Prepare = "prepare",
        NeedAuth = "need-auth",
        Connect = "connect",
        IpConfigGet = "ip-config-get",
        Activated = "activated",
        Failed = "failed",
        Disconnected = "disconnected",
        Unknown = "unknown",
    }

    /// How far the connection reaches.
    ConnectivityState or Unknown {
        None = "none",
        /// A sign-in page stands before the internet.
        Portal = "portal",
        Limited = "limited",
        Full = "full",
        Unknown = "unknown",
    }

    DeviceKind or Unknown {
        Ethernet = "ethernet",
        Wifi = "wifi",
        Bluetooth = "bluetooth",
        Modem = "modem",
        Bond = "bond",
        Vlan = "vlan",
        Bridge = "bridge",
        Generic = "generic",
        Team = "team",
        Tun = "tun",
        IpTunnel = "ip-tunnel",
        Macvlan = "macvlan",
        Vxlan = "vxlan",
        Veth = "veth",
        Macsec = "macsec",
        Dummy = "dummy",
        Ppp = "ppp",
        OvsInterface = "ovs-interface",
        OvsPort = "ovs-port",
        OvsBridge = "ovs-bridge",
        Wpan = "wpan",
        SixLowpan = "6lowpan",
        Wireguard = "wireguard",
        WifiP2p = "wifi-p2p",
        Vrf = "vrf",
        Loopback = "loopback",
        Hsr = "hsr",
        Ipvlan = "ipvlan",
        Geneve = "geneve",
        Unknown = "unknown",
    }

    ConnectionKind or Other {
        Ethernet = "ethernet",
        Wifi = "wifi",
        Bluetooth = "bluetooth",
        Cellular = "cellular",
        Vpn = "vpn",
        Wireguard = "wireguard",
        Bond = "bond",
        Bridge = "bridge",
        Vlan = "vlan",
        Team = "team",
        Tun = "tun",
        Loopback = "loopback",
        Other = "other",
    }

    /// What a Wi-Fi device is doing.
    WifiMode or Unknown {
        Adhoc = "adhoc",
        Infrastructure = "infrastructure",
        AccessPoint = "access-point",
        Mesh = "mesh",
        Unknown = "unknown",
    }
}
