//! Wi-Fi: its state, the networks, saved profiles, connecting, and the secrets that
//! NetworkManager asks for.
//!
//! The daemon implements [`Handler`]. A caller names the unit struct of a method or of a
//! stream.
use crate::{
    EFFECT, OPERATION, READ,
    events::{BandProgress, ConnectProgress, NetworksNews, ScanProgress, SecretEvent},
    examples,
    model::{DisconnectResult, SavedWifiConnection, WifiBand, WifiBandStatus, WifiPowerResult},
    params::{
        BandSetParams, BandStatusParams, ConnectTargetParams, NetworksParams,
        ProfileOperationParams, QrConnectParams, QrPayloadParams, ScanParams, SecretProvideParams,
        SetEnabledParams,
    },
    refusals::{NoOperation, NotDelivered, Problem},
    replies::{
        NetworksReply, Observed, ProfileReply, QrImage, SecretCapabilities, SecretProvided,
        Started, WifiQr,
    },
};

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [crate::NmDaemon];
    table: 0;
    methods {
        /// Reads NetworkManager. That it does not answer is a result and no refusal. Refused
        /// with `Changed` when the state changed during each of two readings.
        Status {
            name: "wifi.status", params: (), result: Observed, refuses: Problem,
            handler: wifi_status, policy: READ, example: (),
            result_example: examples::observed(),
        }
        /// Turns the radio on or off.
        SetEnabled {
            name: "wifi.setEnabled", params: SetEnabledParams, result: WifiPowerResult,
            refuses: Problem, handler: wifi_set_enabled, policy: EFFECT,
            example: SetEnabledParams { enabled: true },
        }
        /// The visible networks, with what is saved of each and what it needs.
        Networks {
            name: "wifi.networks", params: NetworksParams, result: NetworksReply,
            refuses: Problem, handler: wifi_networks, policy: READ,
            example: NetworksParams { refresh_timeout: Some(20), ..NetworksParams::default() },
            result_example: examples::networks(),
        }
        /// Of a profile that is connected.
        BandStatus {
            name: "wifi.band.status", params: BandStatusParams, result: WifiBandStatus,
            refuses: Problem, handler: wifi_band_status, policy: READ,
            example: BandStatusParams { path: examples::profile_path() },
        }
        /// Connects a profile again in another band. When that fails, or is cancelled, the
        /// profile and the connection are as they were.
        SetBand {
            name: "wifi.band.set", params: BandSetParams, result: Started, refuses: Problem,
            then: SettingBand, handler: wifi_band_set, policy: OPERATION,
            example: BandSetParams { path: examples::profile_path(), band: WifiBand::Ghz5 },
        }
        Saved {
            name: "wifi.saved", params: (), result: Vec<SavedWifiConnection>, refuses: Problem,
            handler: wifi_saved, policy: READ, example: (),
        }
        Scan {
            name: "wifi.scan", params: ScanParams, result: Started, refuses: Problem,
            then: Scanning, handler: wifi_scan, policy: OPERATION,
            example: ScanParams { timeout: Some(20), ..ScanParams::default() },
        }
        /// Refused are wrong parameters, and a connect that could not work now: one runs
        /// already, or the access point just turned a password away.
        ConnectTarget {
            name: "wifi.connectTarget", params: ConnectTargetParams, result: Started,
            refuses: Problem, then: Connecting, handler: wifi_connect_target, policy: OPERATION,
            example: ConnectTargetParams {
                target: Some(examples::network_to_connect()),
                ..ConnectTargetParams::default()
            },
        }
        Disconnect {
            name: "wifi.disconnect", params: (), result: DisconnectResult, refuses: Problem,
            handler: wifi_disconnect, policy: EFFECT, example: (),
        }
        /// Reads or changes one saved profile.
        Profile {
            name: "wifi.profile.operation", params: ProfileOperationParams,
            result: ProfileReply, refuses: Problem,
            handler: wifi_profile_operation, policy: EFFECT,
            example: ProfileOperationParams::Forget {
                request_id: "forget-1".into(), key: None,
                target: Some(Box::new(examples::network_to_connect())),
            },
            result_example: examples::shared_profile(),
        }
        /// Says whether the code can be used, and nothing of its passphrase.
        ParseQr {
            name: "wifi.qr.parse", params: QrPayloadParams, result: WifiQr,
            handler: wifi_qr_parse, policy: READ, example: examples::qr_payload(),
        }
        RenderQr {
            name: "wifi.qr.render", params: QrPayloadParams, result: QrImage,
            handler: wifi_qr_render, policy: READ, example: examples::qr_payload(),
        }
        /// [`ConnectTarget`] with the network of a code.
        ConnectQr {
            name: "wifi.qr.connect", params: QrConnectParams, result: Started,
            refuses: Problem, then: Connecting, handler: wifi_qr_connect, policy: OPERATION,
            example: QrConnectParams {
                payload: examples::qr_payload().payload, remember: Some(false), ifname: None,
            },
        }
        CanAskSecrets {
            name: "wifi.secret.capabilities", params: (), result: SecretCapabilities,
            handler: wifi_secret_capabilities, policy: READ, example: (),
        }
        /// Answers a prompt of [`Secrets`].
        ProvideSecret {
            name: "wifi.secret.provide", params: SecretProvideParams, result: SecretProvided,
            refuses: NotDelivered, handler: wifi_secret_provide, policy: EFFECT,
            example: examples::answer_to_prompt(),
        }
    }
    streams {
        /// As [`Status`], which has the same `at` for the same state.
        StatusChanged {
            name: "wifi.status", state: Observed, handler: wifi_status_changed,
            example: examples::observed(),
        }
        /// As [`Networks`]. It asks for no scan.
        NetworksChanged {
            name: "wifi.networks", state: NetworksNews, handler: wifi_networks_changed,
            example: NetworksNews::Changed(examples::networks_delta()),
        }
        /// One scan, from how it is now to its end. The part is its `request_id`.
        Scanning {
            name: "wifi.scan", part: String, part_example: "scan-1".into(),
            state: ScanProgress, refuses: NoOperation, handler: wifi_scanning,
            example: ScanProgress::Scanning { warning: None },
        }
        Connecting {
            name: "wifi.connect", part: String, part_example: "connect-1".into(),
            state: ConnectProgress, refuses: NoOperation, handler: wifi_connecting,
            example: examples::connected(),
        }
        SettingBand {
            name: "wifi.band", part: String, part_example: "band-1".into(),
            state: BandProgress, refuses: NoOperation, handler: wifi_setting_band,
            example: examples::band_progress(),
        }
        /// Whoever watches this is asked for secrets, see [the crate](crate#prompts-for-secrets).
        Secrets {
            name: "wifi.secret", state: SecretEvent, handler: wifi_secrets,
            example: SecretEvent::Requested(examples::prompt()),
        }
    }
}
