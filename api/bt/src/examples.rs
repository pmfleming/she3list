//! Made-up values with every optional part present and no two numbers alike.
use std::sync::Arc;

use shelllist_daemon_core::socket::Secret;

use crate::{
    audio,
    bluetooth::{AdapterUpdated, Outcome, OutcomeState},
    model::*,
    params::{AdapterOperation, DeviceOperationKind},
    refusals::{Fault, Trouble},
    requests::*,
};

pub(crate) const DEVICE: &str = "device-opaque";
pub(crate) const ADAPTER: &str = "adapter-opaque";

pub fn battery() -> Battery {
    Battery {
        id: "left".into(),
        label: "Left".into(),
        component: "left".into(),
        percentage: 70,
        charging: Some(true),
        source: "fast-pair".into(),
        confidence: "vendor".into(),
    }
}

/// Earphones of which everything is known.
pub fn device() -> Device {
    let modes = vec![
        NoiseMode::Transparent,
        NoiseMode::Adaptive,
        NoiseMode::Off,
        NoiseMode::NoiseCancelling,
    ];
    Device {
        key: DEVICE.into(),
        adapter_key: ADAPTER.into(),
        identity: DeviceIdentity {
            name: "Moth \"é\"".into(),
            alias: "Moth".into(),
            remote_name: Some("Moth Buds".into()),
            device_type: "Earbuds".into(),
            address: "02:00:00:00:00:02".into(),
            address_type: "public".into(),
            icon: Some("audio-headset".into()),
            modalias: Some("bluetooth:vFFFFp0002d0002".into()),
        },
        state: DeviceState {
            paired: true,
            bonded: Some(true),
            connected: true,
            trusted: true,
            blocked: false,
            wake_allowed: Some(true),
            legacy_pairing: false,
            last_disconnect: Some(DeviceDisconnect {
                reason: DisconnectReason::Timeout,
                message: "Connection timeout".into(),
                observed_at_ms: 1_800_000_000_000,
            }),
        },
        services: DeviceServices {
            services_resolved: true,
            uuids: vec!["0000110b-0000-1000-8000-00805f9b34fb".into()],
            services: vec![Service {
                uuid: "0000110b-0000-1000-8000-00805f9b34fb".into(),
                label: "Audio Sink".into(),
            }],
        },
        presentation: DevicePresentation {
            icon_id: "earbuds".into(),
            battery: vec![battery()],
            battery_live: true,
            battery_last_known: false,
            components: vec!["left".into(), "right".into(), "case".into()],
            model_id: Some("0a0b0c".into()),
            fast_pair: Some(FastPairFeatures {
                model_id: Some("0a0b0c".into()),
                advertised_capabilities: Some(FastPairAdvertisementCapabilities {
                    le_audio_sharing: true,
                    factory_new: false,
                }),
                ble_address: Some("02:00:00:00:00:03".into()),
                controls_available: true,
                authenticated_controls: true,
                provisioning: Provisioning::Done,
                trusted_model_name: Some("Moth Buds".into()),
                multipoint: Some(FastPairMultipoint {
                    version: 260,
                    supported: true,
                    configurable: true,
                    enabled: false,
                    audio_switch_enabled: true,
                }),
                noise_control: Some(FastPairNoiseControl {
                    version: 1,
                    available_modes: modes.clone(),
                    settable_modes: vec![NoiseMode::Off],
                    active_mode: Some(NoiseMode::Off),
                }),
                last_switch: Some(FastPairSwitchEvent {
                    reason: "media".into(),
                    target: "this-device".into(),
                    target_name: Some("Study".into()),
                    observed_at_ms: 5,
                }),
                audio_switch_seeker_supported: false,
            }),
            noise_control: Some(NoiseControl {
                source: "sony-headphones-control".into(),
                available_modes: modes.clone(),
                settable_modes: modes,
                active_mode: Some(NoiseMode::Adaptive),
            }),
            rssi: Some(-4),
            rssi_kind: Some(RssiKind::BrEdrRelative),
            signal_strength: Some(80),
            signal_level: Some(3),
            signal_live: true,
            present: true,
            last_seen_ms: Some(1_800_000_000_001),
        },
        policy: DevicePolicy {
            reconnect_on_resume: false,
            power_on_connect: false,
            wait_for_services: true,
            fast_pair_controls_enabled: true,
            audio_route_on_connect: AudioRoute::Switch,
            preferred_audio_profile_key: Some("audio-profile-high".into()),
        },
        capabilities: DeviceCapabilities {
            can_pair: false,
            can_connect: false,
            can_disconnect: true,
            can_remove: true,
            can_trust: true,
            can_block: true,
            can_wake: true,
            can_rename: true,
            can_send_file: true,
            can_provision_fast_pair: false,
            can_set_multipoint: true,
            can_set_noise_control: true,
            unsupported: vec![
                Unsupported::Pair,
                Unsupported::Connect,
                Unsupported::ProvisionFastPair,
            ],
        },
    }
}

pub fn snapshot() -> Snapshot {
    Snapshot {
        radio: RadioState {
            available: true,
            operational: true,
            powered: true,
            adapter_count: 1,
            rfkill_present: true,
            soft_blocked: false,
            hard_blocked: false,
        },
        keyring: Keyring::Open,
        keys_waiting: 1,
        management: ManagementPolicy {
            preferred_adapter_key: ADAPTER.into(),
            ..ManagementPolicy::default()
        },
        adapters: vec![Adapter {
            key: ADAPTER.into(),
            name: "hci0".into(),
            alias: "Study".into(),
            address: "02:00:00:00:00:A0".into(),
            address_type: "public".into(),
            powered: true,
            discovering: true,
            discoverable: false,
            pairable: true,
            discoverable_timeout: 180,
            pairable_timeout: u32::MAX,
            modalias: Some("usb:vFFFFp0001d0001".into()),
        }],
        devices: vec![device()],
        left_over: vec![LeftOver {
            key: "device-left-over".into(),
            adapter_key: ADAPTER.into(),
            address: "02:00:00:00:00:09".into(),
            icon: Some("audio-headset".into()),
            device_type: "Earbuds".into(),
            has_key: true,
        }],
    }
}

pub fn bluetooth() -> Bluetooth {
    Bluetooth {
        revision: 9_007_199_254_740_993,
        seen: Seen::There(Arc::new(snapshot())),
    }
}

pub fn adapter_updated() -> AdapterUpdated {
    let fault = Fault::Said(Trouble::Rejected);
    let outcomes = [
        (
            AdapterOperation::SetAlias("Computer".into()),
            OutcomeState::Applied,
        ),
        (
            AdapterOperation::SetDiscoverableTimeout(120),
            OutcomeState::Unknown(fault),
        ),
        (
            AdapterOperation::SetPairableTimeout(0),
            OutcomeState::NotAttempted,
        ),
    ];
    AdapterUpdated {
        outcomes: outcomes
            .map(|(setting, state)| Outcome { setting, state })
            .into(),
        after: Some(snapshot()),
    }
}

pub fn sound() -> audio::Sound {
    use audio::{Device, Endpoint, EndpointKind, EndpointState, Profile, ProfileMode};
    let device = Device {
        device_key: DEVICE.into(),
        active_profile_key: Some("audio-profile-high".into()),
        profiles: vec![Profile {
            key: "audio-profile-high".into(),
            label: "High \"fidelity\" é".into(),
            mode: ProfileMode::HighFidelity,
            codec: Some("AAC".into()),
            available: true,
            priority: -1,
        }],
        endpoints: vec![Endpoint {
            key: "audio-endpoint-opaque".into(),
            kind: EndpointKind::Sink,
            codec: Some("AAC".into()),
            state: EndpointState::Running,
            is_default: true,
        }],
    };
    audio::Sound {
        revision: 4,
        seen: audio::SoundSeen::There(Arc::new(vec![device])),
    }
}

pub fn default_set() -> audio::DefaultSet {
    audio::DefaultSet {
        route: audio::DefaultRouteOutcome {
            configured: true,
            effective: false,
        },
        devices: None,
    }
}

pub fn operation(stage: Stage) -> Operation {
    Operation {
        request_id: "operation-example".into(),
        revision: 3,
        device_key: DEVICE.into(),
        kind: DeviceOperationKind::Connect,
        stage,
        snapshot: stage.is_over().then(|| Arc::new(snapshot())),
    }
}

pub fn scan(state: ScanState) -> Scan {
    Scan {
        request_id: "scan-1".into(),
        adapter_key: Some(ADAPTER.into()),
        timeout_ms: 15_000,
        state,
        snapshot: state.is_over().then(|| Arc::new(snapshot())),
    }
}

pub fn scans_stopped() -> ScansStopped {
    ScansStopped {
        scans: vec![Scan {
            snapshot: None,
            ..scan(ScanState::Cancelled)
        }],
        after: Some(Arc::new(snapshot())),
    }
}

pub fn file(state: FileState) -> File {
    File {
        request_id: "obex-transfer-1".into(),
        direction: Direction::Outgoing,
        device_key: DEVICE.into(),
        device_name: Some("Moth".into()),
        file_name: "star.txt".into(),
        media_type: Some("text/plain".into()),
        state,
        transferred: 6,
        size: 7,
    }
}

pub fn prompts() -> Prompts {
    let number = Secret::new("made up".into());
    Prompts {
        open: vec![Arc::new(Prompt {
            request_id: "pairing-2".into(),
            device_key: DEVICE.into(),
            asks: Asks::Confirmation { number },
            timeout_ms: Some(60_000),
        })],
        ended: vec![EndedPrompt {
            request_id: "pairing-1".into(),
            device_key: DEVICE.into(),
            kind: PromptKind::Passkey,
            reason: PromptEnd::TimedOut,
        }],
    }
}

pub fn requests() -> Requests {
    let listed = |stage| Operation {
        snapshot: None,
        ..operation(stage)
    };
    Requests {
        operations: Operations {
            active: vec![listed(Stage::WaitingForKeyring)],
            recent: vec![listed(Stage::Failed(Fault::Failed { ticket: 8 }))],
        },
        scans: vec![scan(ScanState::Searching)],
        pairing: prompts(),
        files: vec![file(FileState::Asked { timeout_ms: 60_000 })],
    }
}
