//! One declaration binds the types, names, examples and replies of a method. The daemon
//! implements [`Handler`]; a caller names the unit struct of the method.
//!
//! The contract was published before it had types, so each entry of the [registry] is the
//! old one: [`published`]. It has no policies, and the daemon sets no deadline for a method;
//! the limits of the framework hold for all of them together.
//!
//! [registry]: crate::registry()
use std::sync::Arc;

use serde_json::{Value, json};

use crate::{
    model::Snapshot,
    params::{
        AdapterChanges, AdapterOperation, AdapterOperationParams, AdapterUpdate, AudioRoute,
        DeviceOperation, DeviceOperationParams, DevicePolicyChange, DevicePolicyUpdate,
        LaunchState, ManagementChange, ObexAnswer, ObexSend, OperationStatusParams, PairingAnswer,
        Param, ScanParams, SetDefault, SetPowered, SetProfile,
    },
    registry::published,
    replies::{
        AdapterReply, AudioChangeReply, AudioReply, ObexAnswered, ObexCapabilities,
        PairingAnswered, Reply, ScanReply, StateReply,
    },
    requests::{ObexEvent, OperationEvent, Requests},
    stream,
};

const DEVICE: &str = "device-opaque";
const ADAPTER: &str = "adapter-opaque";

shelllist_daemon_core::declare_api! {
    daemons: [crate::BtDaemon];
    reply: Reply;
    Describe {
        name: "bluetooth.protocol.describe", params: Value, result: Value, handler: describe,
        reply: |registry| Reply::Described { registry }, response_key: "registry",
        example: json!({}),
        registry: published(Method::Describe,
            "Return machine-readable bt-api methods, schemas, streams, operations, and errors."),
    }
    GetSnapshot {
        name: "bluetooth.snapshot", params: Value, result: StateReply, handler: snapshot,
        reply: Reply::State, response_key: "snapshot", whole_body: true,
        stream: stream::CHANGED, example: json!({}),
        registry: published(Method::GetSnapshot,
            "Return the current radio, adapter, device, and policy snapshot."),
    }
    Power {
        name: "bluetooth.setPowered", params: SetPowered, result: Arc<Snapshot>, handler: set_powered,
        reply: |snapshot| Reply::Changed { snapshot }, response_key: "snapshot",
        stream: stream::CHANGED, example: SetPowered { adapter_key: None, powered: true },
        registry: published(Method::Power, "Set global or adapter Bluetooth power."),
    }
    Scan {
        name: "bluetooth.scan", params: ScanParams, result: ScanReply, handler: scan,
        reply: Reply::Scan, response_key: "scan", whole_body: true,
        stream: stream::SCAN,
        example: ScanParams::Start {
            adapter_key: Some(ADAPTER.into()),
            timeout_ms: ScanParams::DEFAULT_TIMEOUT_MS,
        },
        registry: published(Method::Scan,
            "Acquire or release a bounded caller-owned discovery lease."),
    }
    OperateAdapter {
        name: "bluetooth.adapter.operation", params: AdapterOperationParams, result: Arc<Snapshot>, handler: adapter_operation,
        reply: |snapshot| Reply::Changed { snapshot }, response_key: "snapshot",
        stream: stream::CHANGED,
        example: AdapterOperationParams {
            key: ADAPTER.into(),
            operation: AdapterOperation::SetDiscoverable { discoverable: true.into() },
        },
        registry: published(Method::OperateAdapter, "Mutate one adapter setting."),
    }
    UpdateAdapter {
        name: "bluetooth.adapter.update", params: AdapterUpdate, result: AdapterReply, handler: adapter_update,
        reply: Reply::Adapter, response_key: "adapter_batch", whole_body: true,
        stream: stream::CHANGED,
        example: AdapterUpdate {
            key: ADAPTER.into(),
            changes: AdapterChanges {
                alias: Some("Computer".into()),
                discoverable_timeout: Some(120),
                pairable_timeout: Some(0),
            },
        },
        registry: published(Method::UpdateAdapter,
            "Apply a validated adapter patch in alias/discoverable_timeout/pairable_timeout order. Returns per-field applied/unknown/not-attempted outcomes; stops on error, without rollback or replay. Survives caller disconnect, but not daemon restart. Snapshot failure does not erase write acknowledgements."),
    }
    UpdateManagement {
        name: "bluetooth.management.update", params: Param<ManagementChange>, result: Arc<Snapshot>, handler: management_update,
        reply: |snapshot| Reply::Changed { snapshot }, response_key: "snapshot",
        stream: stream::CHANGED,
        example: ManagementChange {
            launch_state: Some(LaunchState::Remember),
            reconnect_on_resume: Some(true),
            trust_after_pair: Some(true),
            preferred_adapter_key: Some(ADAPTER.into()),
            show_blocked_devices: Some(false),
            show_recent_devices: Some(false),
        }.into(),
        registry: published(Method::UpdateManagement, "Update persistent global Bluetooth policy."),
    }
    UpdateDevicePolicy {
        name: "bluetooth.device.policy.update", params: DevicePolicyUpdate, result: Arc<Snapshot>, handler: device_policy_update,
        reply: |snapshot| Reply::Changed { snapshot }, response_key: "snapshot",
        stream: stream::CHANGED,
        example: DevicePolicyUpdate {
            key: DEVICE.into(),
            changes: DevicePolicyChange {
                reconnect_on_resume: Some(Some(true)),
                trust_after_pair: Some(Some(true)),
                power_on_connect: Some(Some(true)),
                wait_for_services: Some(Some(true)),
                fast_pair_controls_enabled: Some(Some(true)),
                audio_route_on_connect: Some(Some(AudioRoute::Keep)),
                preferred_audio_profile_key: Some(None),
            }.into(),
        },
        registry: published(Method::UpdateDevicePolicy,
            "Update persistent policy for one device; null clears an override."),
    }
    GetObex {
        name: "bluetooth.obex.snapshot", params: Value, result: ObexCapabilities, handler: obex_snapshot,
        reply: |obex| Reply::Obex { obex }, response_key: "obex",
        example: json!({}),
        registry: published(Method::GetObex, "Return object-push capabilities."),
    }
    SendFile {
        name: "bluetooth.obex.send", params: ObexSend, result: ObexEvent, handler: obex_send,
        reply: |transfer| Reply::Transfer { transfer }, response_key: "transfer",
        stream: stream::OBEX,
        example: ObexSend { device_key: DEVICE.into(), path: "/selected/file".into() },
        registry: published(Method::SendFile, "Start an outgoing object-push transfer."),
    }
    AnswerFile {
        name: "bluetooth.obex.respond", params: ObexAnswer, result: ObexAnswered, handler: obex_respond,
        reply: |authorization| Reply::Authorization { authorization }, response_key: "authorization",
        stream: stream::OBEX,
        example: ObexAnswer { request_id: "obex-incoming-1".into(), accept: true },
        registry: published(Method::AnswerFile,
            "Answer an incoming object-push authorization request."),
    }
    GetAudio {
        name: "bluetooth.audio.snapshot", params: Value, result: AudioReply, handler: audio_snapshot,
        reply: Reply::Audio, response_key: "audio_devices", whole_body: true,
        example: json!({}),
        registry: published(Method::GetAudio,
            "Return Bluetooth PipeWire cards, profiles, and endpoints."),
    }
    SetAudioProfile {
        name: "bluetooth.audio.setProfile", params: SetProfile, result: AudioChangeReply, handler: audio_set_profile,
        reply: Reply::AudioChanged, response_key: "audio_devices", whole_body: true,
        example: SetProfile {
            device_key: DEVICE.into(),
            profile_key: "audio-profile-opaque".into(),
            remember: true,
        },
        registry: published(Method::SetAudioProfile,
            "Activate an available Bluetooth audio profile; remember=true persists it under the same device gate and returns profile_outcome with explicit partial success. Never automatically replay an uncertain write."),
    }
    SetAudioDefault {
        name: "bluetooth.audio.setDefault", params: SetDefault, result: AudioChangeReply, handler: audio_set_default,
        reply: Reply::AudioChanged, response_key: "audio_devices", whole_body: true,
        stream: stream::AUDIO,
        example: SetDefault {
            device_key: DEVICE.into(),
            endpoint_key: "audio-endpoint-opaque".into(),
        },
        registry: published(Method::SetAudioDefault,
            "Make a Bluetooth sink or source the PipeWire default."),
    }
    GetRequests {
        name: "bluetooth.requests.snapshot", params: Value, result: Requests, handler: requests_snapshot,
        reply: |requests| Reply::Requests { requests }, response_key: "requests",
        example: json!({}),
        registry: published(Method::GetRequests,
            "Recover caller-owned operations and current scan/pairing observations after reconnect or event loss. Absence is not an operation outcome."),
    }
    OperationStatus {
        name: "bluetooth.operation.status", params: OperationStatusParams, result: OperationEvent, handler: operation_status,
        reply: |operation_status| Reply::Status { operation_status }, response_key: "operation_status",
        example: OperationStatusParams { request_id: "operation-opaque".into() },
        registry: published(Method::OperationStatus,
            "Read caller-owned active or retained terminal device-operation status without replay. Terminal results retain at most 64 entries for five minutes; missing, foreign or expired IDs return request-not-found, never success."),
    }
    OperateDevice {
        name: "bluetooth.device.operation", params: DeviceOperationParams, result: OperationEvent, handler: device_operation,
        reply: |operation| Reply::Operation { operation }, response_key: "operation",
        stream: stream::OPERATION,
        example: DeviceOperationParams {
            key: DEVICE.into(),
            operation: DeviceOperation::Connect {
                power_on: Some(true).into(),
                trust: Some(false).into(),
                wait_for_services: Some(true).into(),
            },
        },
        registry: published(Method::OperateDevice, "Start a cancellable staged device operation."),
    }
    AnswerPairing {
        name: "bluetooth.pairing.respond", params: PairingAnswer, result: PairingAnswered, handler: pairing_respond,
        reply: |result| Reply::Paired { result }, response_key: "result",
        stream: stream::PAIRING,
        example: PairingAnswer { request_id: "pairing-1".into(), accept: true, value: None },
        registry: published(Method::AnswerPairing, "Answer an active pairing-agent prompt."),
    }
}
