//! Made-up values, for the tests that the declarations write and for those of the daemon.
use crate::{
    clock::{Epoch, Revision},
    events::*,
    model::*,
    params::*,
    refusals::{Failure, Problem},
    replies::*,
};
use shelllist_daemon_core::socket::{Refused, Secret};

const PROFILE: &str = "/org/freedesktop/NetworkManager/Settings/1";
const ACTIVE: &str = "/org/freedesktop/NetworkManager/ActiveConnection/1";
const DEVICE: &str = "/org/freedesktop/NetworkManager/Devices/3";
const POINT: &str = "/org/freedesktop/NetworkManager/AccessPoint/7";
const UUID: &str = "0f6c0000-0000-4000-8000-000000000001";
/// Not text, which the name of a network need not be.
const SSID: &[u8] = b"Caf\xe9";

fn secret(text: &str) -> Secret<String> {
    Secret::new(text.into())
}

pub fn profile_path() -> NmObjectPath {
    PROFILE.parse().expect("a path")
}

pub fn access_point() -> AccessPoint {
    AccessPoint {
        ssid: String::from_utf8_lossy(SSID).into_owned(),
        ssid_bytes: SSID.into(),
        active: true,
        security: Security::Wpa2Or3,
        strength: 71,
        frequency: 5180,
        channel: 36,
        band: "5".into(),
        mode: "infrastructure".into(),
        max_bitrate_mbps: 540,
        bandwidth_mhz: 80,
        ssid_hex: "436166e9".into(),
        wpa_flags_label: "(none)".into(),
        rsn_flags_label: "pair_ccmp group_ccmp psk sae".into(),
        bssid: "02:00:00:00:00:01".into(),
        last_seen: 4321,
        last_seen_age_ms: Some(1500),
        path: POINT.into(),
        device_path: DEVICE.into(),
        device_iface: "wlan0".into(),
        flags: 1,
        wpa_flags: 2,
        rsn_flags: 1416,
    }
}

pub fn saved() -> SavedWifiConnection {
    SavedWifiConnection {
        path: PROFILE.into(),
        id: "Café".into(),
        ssid: String::from_utf8_lossy(SSID).into_owned(),
        ssid_bytes: SSID.into(),
        remember: Some(true),
        autoconnect: true,
        casting_enabled: false,
        privacy: ProfilePrivacy::default(),
    }
}

pub fn network() -> NetworkEntry {
    NetworkEntry {
        access_point: access_point(),
        security_class: SecurityClass::Personal,
        key: "ssid-hex:436166e9|security:personal|ifname:776c616e30".into(),
        access_points: vec![access_point()],
        primary_profile: Some(saved()),
        profiles: vec![saved()],
        capabilities: NetworkCapabilities {
            readiness: ConnectionReadiness::Ready,
            has_profile: true,
            can_share_qr: true,
        },
        auth: NetworkAuth::new(
            AuthKind::SavedProfile,
            vec!["wpa-psk".into(), "sae".into()],
            vec![],
            vec!["password".into()],
            Some("note".into()),
        ),
        connect_prompt: prompt_for_connect(),
        share: NetworkShareHint {
            shareable: true,
            reason: None,
            requires_profile_secret_check: true,
            profile_path: Some(PROFILE.into()),
            qr_payload: None,
        },
        portal_hint: NetworkPortalHint {
            auto_open_on_connect: true,
            reason: Some("portal".into()),
        },
        last_connection: Some(ConnectionDetails {
            ip4: Some(ip("192.0.2.5", 24)),
            ip6: Some(ip("2001:db8::5", 64)),
            wireless: Some(wireless()),
            metered: Some(metered()),
            active_since_ms: Some(101),
            updated_at_ms: 102,
        }),
    }
}

fn prompt_for_connect() -> NetworkConnectPrompt {
    NetworkConnectPrompt {
        kind: PromptKind::Enterprise,
        required_fields: vec!["enterprise.identity".into(), "password".into()],
        optional_fields: vec!["enterprise.anonymous_identity".into()],
        message: Some("A login".into()),
        enterprise_defaults: Some(EnterpriseAuth {
            eap: vec!["peap".into()],
            phase2_auth: Some("mschapv2".into()),
            system_ca_certs: Some(true),
            ..EnterpriseAuth::default()
        }),
    }
}

fn ip(address: &str, prefix: u32) -> IpStatus {
    IpStatus {
        address: Some(address.into()),
        prefix: Some(prefix),
        addresses: vec![IpAddressEntry {
            address: address.into(),
            prefix,
        }],
        gateway: Some("192.0.2.1".into()),
        dns: vec!["192.0.2.53".into()],
        domains: vec!["example.org".into()],
        searches: vec!["example.org".into()],
        routes: vec![IpRouteEntry {
            dest: "0.0.0.0".into(),
            prefix: 0,
            next_hop: Some("192.0.2.1".into()),
            metric: Some(600),
        }],
        dhcp_lease: Some(DhcpLeaseStatus {
            server_identifier: Some("192.0.2.1".into()),
            domain_name: Some("example.org".into()),
            lease_time_seconds: Some(3600),
            expires_at_ms: Some(103),
        }),
    }
}

fn wireless() -> WirelessStatus {
    WirelessStatus {
        bitrate_mbps: Some(540),
        tx_bitrate_mbps: Some(520.5),
        rx_bitrate_mbps: Some(530.25),
        mac_address: Some("02:00:00:00:00:02".into()),
    }
}

fn metered() -> MeteredStatus {
    MeteredStatus {
        code: 4,
        state: "guess-no".into(),
        metered: Some(false),
        guessed: true,
    }
}

fn radios() -> RadioStatus {
    RadioStatus {
        wireless_enabled: true,
        wireless_hardware_enabled: true,
        wireless_available: true,
        wwan_enabled: false,
        wwan_hardware_enabled: true,
        wwan_available: false,
        airplane_mode: false,
    }
}

pub fn reason() -> TypedReason {
    TypedReason {
        code: 15,
        name: "dhcp-start-failed".into(),
        category: ReasonCategory::AddressAssignment,
    }
}

pub fn connectivity() -> ConnectivityStatus {
    ConnectivityStatus {
        code: 2,
        state: ConnectivityState::Portal,
        captive_portal: true,
        full: false,
        check_uri: Some("http://check.example.org/".into()),
        check_enabled: true,
        check_available: true,
        primary_connection: Some(Box::new(identity())),
    }
}

fn identity() -> PrimaryConnectionIdentity {
    PrimaryConnectionIdentity {
        path: ACTIVE.into(),
        id: "Café".into(),
        uuid: UUID.into(),
        connection_type: "802-11-wireless".into(),
        type_name: Some("wifi".into()),
        device_iface: Some("wlan0".into()),
    }
}

pub fn status() -> WifiStatus {
    WifiStatus {
        hidden_prompt: HiddenPrompt {
            fields: vec![prompts::Field {
                key: "password".into(),
                required: true,
                password: true,
                value: "".into(),
            }],
            security_modes: vec![prompts::SecurityChoice {
                id: "wep".into(),
                security: Security::Wep,
                key_mgmt: "none".into(),
                wep_key_type: Some(WepKeyType::Phrase),
                enterprise: false,
                required_fields: vec!["password".into()],
            }],
        },
        enabled: true,
        radios: radios(),
        active: true,
        device_iface: Some("wlan0".into()),
        device_path: Some(DEVICE.into()),
        active_connection_path: Some(ACTIVE.into()),
        access_point: Some(access_point()),
        network: Some(network()),
        profile: Some(saved()),
        connectivity: Some(connectivity()),
        ip4: Some(ip("192.0.2.5", 24)),
        ip6: None,
        wireless: Some(wireless()),
        metered: Some(metered()),
        active_since_ms: Some(104),
        link: Some(LinkStateStatus {
            device_state: 100,
            device_state_name: DeviceState::Activated,
            device_state_reason: reason(),
            active_connection_state: Some(2),
            active_connection_state_name: Some(ActiveState::Activated),
            active_connection_state_flags: Some(12),
            primary: true,
            default4: true,
            default6: false,
        }),
    }
}

fn epoch(name: &str) -> Epoch {
    Epoch::try_from(name.to_owned()).expect("a name")
}

fn revision(number: u64) -> Revision {
    Revision::new(number).expect("one that there is")
}

pub fn observed() -> Observed {
    Observed {
        at: Publication {
            epoch: epoch("epoch-2"),
            revision: revision(7),
            previous_epoch: Some(epoch("epoch-1")),
        },
        what: StatusReading::Available(Box::new(status())),
    }
}

fn snapshot() -> NetworkSnapshotMetadata {
    NetworkSnapshotMetadata {
        source: NetworkSnapshotSource::Scan,
        updated_at_ms: 105,
        age_ms: 106,
        stale: false,
        scanning: true,
        refresh_requested: false,
    }
}

pub fn networks() -> NetworksReply {
    NetworksReply {
        networks: vec![network()],
        snapshot: snapshot(),
    }
}

pub fn networks_delta() -> NetworksDelta {
    NetworksDelta {
        added: vec![network()],
        removed: vec![],
        changed: vec![network()],
        snapshot: snapshot(),
        initial: false,
        epoch: epoch("epoch-1"),
        base_revision: Some(revision(4)),
        revision: revision(5),
    }
}

/// The text of a code. Its passphrase is made up.
pub fn qr_payload() -> QrPayloadParams {
    QrPayloadParams {
        payload: secret("WIFI:T:WPA;S:Example;P:made-up-passphrase;;"),
    }
}

pub fn shared_profile() -> ProfileReply {
    ProfileReply::Share(WifiSharePayload {
        status: ShareStatus::Ok,
        shareable: true,
        reason: None,
        path: PROFILE.into(),
        id: "Example".into(),
        ssid: "Example".into(),
        auth_type: Some("WPA".into()),
        qr_payload: Some(qr_payload().payload),
        qr_svg: Some(secret("<svg/>")),
        password: Some(secret("made-up-passphrase")),
        version: Some("version".into()),
    })
}

/// The saved secrets of a WEP profile, which has more than one.
pub fn saved_secret() -> ProfileReply {
    let key = |name: &str| (name.to_owned(), secret("made-up-passphrase"));
    ProfileReply::Secret(WifiProfileSecret {
        path: PROFILE.into(),
        available: true,
        kind: "wep".into(),
        setting_name: Some("802-11-wireless-security".into()),
        secret_keys: vec!["wep-key0".into(), "wep-key1".into()],
        primary_secret_key: Some("wep-key0".into()),
        values: [key("wep-key0"), key("wep-key1")].into(),
    })
}

pub fn qr_image() -> QrImage {
    QrImage {
        ssid: "Example".into(),
        qr_payload: qr_payload().payload,
        qr_svg: secret("<svg/>"),
        password: Some(secret("made-up-passphrase")),
    }
}

pub fn prompt() -> SecretPrompt {
    SecretPrompt {
        request_id: "secret-1".into(),
        connection_path: PROFILE.into(),
        setting_name: "802-11-wireless-security".into(),
        hints: vec!["psk".into()],
        secret_keys: vec!["psk".into()],
        primary_secret_key: Some("psk".into()),
        flags: 5,
        flag_details: SecretPromptFlags {
            allow_interaction: true,
            request_new: false,
            user_requested: true,
            wps_pbc: false,
            only_system: false,
            no_errors: false,
        },
        plugin_defined_secret_names: false,
        save_supported: true,
        save_required: false,
        storage_provider: "networkmanager".into(),
        migration_required: false,
        timeout_ms: 120_000,
    }
}

pub fn answer_to_prompt() -> SecretProvideParams {
    SecretProvideParams {
        request_id: "secret-1".into(),
        save: true,
        password: None,
        values: [("psk".to_owned(), secret("made-up-passphrase"))].into(),
        cancel: false,
    }
}

pub fn target() -> ConnectTargetIdentity {
    ConnectTargetIdentity {
        network_key: Some(network().key),
        ssid: "Caf\u{fffd}".into(),
        ssid_bytes: SSID.into(),
        ssid_hex: "436166e9".into(),
        device_iface: Some("wlan0".into()),
        device_path: Some(DEVICE.into()),
        access_point_path: Some(POINT.into()),
        bssid: Some("02:00:00:00:00:01".into()),
    }
}

pub fn connected() -> ConnectProgress {
    ConnectProgress {
        revision: revision(5),
        target: target(),
        step: ConnectStep::Connected(Box::new(ConnectResult {
            recovery_prompt: None,
            status: ConnectStatus::Connected,
            reason: None,
            path: Some(ConnectEnginePath::Dbus),
            ssid: "Caf\u{fffd}".into(),
            message: "Connected".into(),
            connectivity: Some(connectivity()),
            active_connection: Some(Box::new(identity())),
            suggest_open_portal: true,
            attempts: vec![ConnectAttemptSummary {
                attempt: 1,
                status: AttemptStatus::Connected,
                reason: None,
                bssid: Some("02:00:00:00:00:01".into()),
                band: Some("5".into()),
                channel: Some(36),
                duration_ms: 1200,
                message: "connected".into(),
            }],
            fallback_used: false,
        })),
    }
}

/// A connect that failed before NetworkManager was asked.
pub fn not_connected() -> ConnectProgress {
    ConnectProgress {
        revision: revision(2),
        target: target(),
        step: ConnectStep::Failed(Box::new(ConnectFailed {
            reason: Some(ConnectFailureReason::SecretRequired),
            failure: Failure {
                why: Refused::Said(Problem::SecretRequired),
                reason: Some(reason()),
            },
            attempt: Attempt::NotTried {
                recovery_prompt: Some(Box::new(prompt_for_connect())),
            },
        })),
    }
}

pub fn finished() -> RequestStatus {
    RequestStatus::Finished {
        revision: revision(5),
        outcome: Box::new(connected()),
    }
}

pub fn band_progress() -> BandProgress {
    BandProgress {
        path: PROFILE.into(),
        requested_band: WifiBand::Ghz5,
        step: BandStep::Selected(Box::new(WifiBandSelectionResult {
            status: BandSelectionStatus::Selected,
            changed: true,
            band: WifiBandStatus {
                path: PROFILE.into(),
                id: "Café".into(),
                ssid: "Café".into(),
                device_iface: "wlan0".into(),
                current: WifiBand::Ghz5,
                selected: WifiBand::Ghz5,
                available: vec![WifiBand::Auto, WifiBand::Ghz2_4, WifiBand::Ghz5],
            },
            message: "Selected".into(),
        })),
    }
}

pub fn statistics() -> StatisticsProgress {
    StatisticsProgress {
        device_path: DEVICE.into(),
        device_iface: "wlan0".into(),
        interval_ms: 1000,
        step: StatisticsStep::Sampled(DeviceStatisticsSample {
            rx_bytes: 201,
            tx_bytes: 202,
            rx_bytes_per_second: Some(203.5),
            tx_bytes_per_second: None,
            interval_ms: 204,
            sampled_at_ms: 205,
        }),
    }
}

pub fn health() -> HealthNews {
    HealthNews::Changed(Box::new(NetworkHealthEvent {
        subject: HealthSubject::Device,
        state: 120,
        state_name: "failed".into(),
        previous_state: Some(70),
        previous_state_name: Some("ip-config".into()),
        reason: reason(),
        user_requested: false,
        unexpected: true,
        transition_kind: HealthTransitionKind::Failure,
        notification_recommended: true,
        severity: HealthSeverity::Error,
        message: Some("No address".into()),
        suggested_actions: vec!["retry".into()],
        device_path: Some(DEVICE.into()),
        device_iface: Some("wlan0".into()),
        device_type: Some(2),
        active_connection_path: Some(ACTIVE.into()),
        profile_path: Some(PROFILE.into()),
        id: Some("Café".into()),
        uuid: Some(UUID.into()),
        connection_type: Some("802-11-wireless".into()),
        at_ms: 301,
    }))
}

pub fn hotspot() -> HotspotStatus {
    HotspotStatus {
        active: true,
        device_path: Some(DEVICE.into()),
        device_iface: Some("wlan0".into()),
        ssid: Some("Example".into()),
        ssid_hex: Some("4578616d706c65".into()),
        band: Some(WifiBand::Ghz2_4),
        channel: Some(6),
        security: Some(HotspotSecurity::WpaPsk),
        hidden: false,
        profile_path: Some(PROFILE.into()),
        active_connection: Some(ACTIVE.into()),
        state: Some(2),
        state_name: Some(ActiveState::Activated),
        share: Some(HotspotShare {
            ssid: "Example".into(),
            auth_type: "WPA".into(),
            hidden: false,
            qr_payload: qr_payload().payload,
        }),
    }
}

pub fn hotspot_started() -> HotspotProgress {
    HotspotProgress::Started(Box::new(HotspotStartResult {
        status: HotspotStartStatus::Started,
        message: "Started".into(),
        generated_passphrase: true,
        generated_ssid: false,
        passphrase: secret("made-up-passphrase"),
        hotspot: hotspot(),
    }))
}

pub fn vpn() -> VpnStatus {
    VpnStatus {
        active: vec![VpnActiveStatus {
            path: ACTIVE.into(),
            id: "Office".into(),
            uuid: UUID.into(),
            connection_type: "vpn".into(),
            service_type: Some("org.freedesktop.NetworkManager.openvpn".into()),
            plugin: Some("openvpn".into()),
            banner: Some("Hello".into()),
            vpn_state: Some(5),
            vpn_state_name: Some(VpnState::Activated),
            reason: Some(reason()),
            active_state: 2,
            active_state_name: ActiveState::Activated,
            profile_path: Some(PROFILE.into()),
            specific_object: Some(ACTIVE.into()),
            devices: vec![DEVICE.into()],
            activated_at_ms: Some(401),
            duration_ms: Some(402),
            default4: true,
            default6: false,
        }],
    }
}

pub fn inventory() -> NetworkInventory {
    NetworkInventory {
        networking_enabled: true,
        primary_connection: Some(ACTIVE.into()),
        activating_connection: None,
        devices: vec![NetworkDeviceSummary {
            path: DEVICE.into(),
            interface: "wlan0".into(),
            ip_interface: Some("wlan0".into()),
            device_type: 2,
            type_name: DeviceKind::Wifi,
            state: 100,
            state_name: DeviceState::Activated,
            state_reason: reason(),
            managed: true,
            autoconnect: true,
            driver: Some("made-up".into()),
            firmware_version: Some("1".into()),
            hw_address: Some("02:00:00:00:00:02".into()),
            mtu: Some(1500),
            carrier: Some(true),
            speed_mbps: Some(1000),
            active_connection: Some(ACTIVE.into()),
            available_connections: vec![PROFILE.into()],
        }],
        connections: vec![NetworkConnectionSummary {
            path: PROFILE.into(),
            id: "Café".into(),
            uuid: UUID.into(),
            connection_type: "802-11-wireless".into(),
            type_name: ConnectionKind::Wifi,
            autoconnect: true,
            autoconnect_priority: -1,
            timestamp_ms: Some(501),
            interface_name: Some("wlan0".into()),
            permissions: vec!["user:example:".into()],
            available_devices: vec![DEVICE.into()],
            active_connection: Some(ACTIVE.into()),
        }],
        active_connections: vec![ActiveConnectionSummary {
            path: ACTIVE.into(),
            id: "Café".into(),
            uuid: UUID.into(),
            connection_type: "802-11-wireless".into(),
            state: 2,
            state_name: ActiveState::Activated,
            state_flags: 12,
            vpn: false,
            default4: true,
            default6: false,
            profile_path: Some(PROFILE.into()),
            specific_object: Some(POINT.into()),
            devices: vec![DEVICE.into()],
        }],
    }
}

pub fn portal() -> PortalDecision {
    PortalDecision {
        decision: PortalChoice::Launch,
        intent: Some(PortalIntent {
            launch_id: "opaque-launch-id".into(),
            episode: "episode".into(),
            url: "http://check.example.org/".into(),
            reason: PortalMode::Manual,
            expires_at_ms: 601,
        }),
    }
}

pub fn logs() -> LogPage {
    LogPage {
        records: vec![LogRecord {
            id: 41,
            timestamp_ms: 701,
            run_ms: 700,
            level: LogLevel::Info,
            target: "nm_daemon::daemon".into(),
            message: "started".into(),
            fields: vec![
                LogField {
                    name: "ssid".into(),
                    value: LogValue::Text("Café".into()),
                },
                LogField {
                    name: "attempts".into(),
                    value: LogValue::Other("2".into()),
                },
            ],
            cut: false,
        }],
        more: true,
        newest: 42,
    }
}

/// A hidden network, described and not named by its key.
pub fn network_to_connect() -> WifiConnectTarget {
    WifiConnectTarget {
        ssid: Ssid::from_bytes(SSID.into()).expect("a name"),
        ap_path: Some(POINT.parse().expect("a path")),
        bssid: Some("02:00:00:00:00:01".parse().expect("an address")),
        ifname: Some("wlan0".parse().expect("an interface")),
        device_path: Some(DEVICE.parse().expect("a path")),
        connection_name: Some("Café".into()),
        private: true,
        hidden: true,
        security: Some(Security::Enterprise),
        key_mgmt: Some("wpa-eap".into()),
        enterprise: prompt_for_connect().enterprise_defaults,
        profile: TargetProfileSettings {
            remember: Some(true),
            autoconnect: Some(false),
            autoconnect_priority: Some(-3),
            metered: Some("yes".into()),
            cloned_mac_address: Some("stable".into()),
            send_hostname: Some(false),
            ipv4: Some(TargetIpSettings {
                method: Some("manual".into()),
                addresses: vec![TargetIpAddress {
                    address: "192.0.2.6".into(),
                    prefix: 24,
                }],
                ..TargetIpSettings::default()
            }),
            ipv6: None,
        },
    }
}
