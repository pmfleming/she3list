//! The one table of this api.
//!
//! The daemon implements [`Handler`]. A caller names the unit struct of a method or of a
//! stream.
use shelllist_daemon_core::{ExecutionMode, MethodPolicy, Sensitivity, socket::Secret};

use crate::{
    audio::{DefaultSet, ProfileSet, Sound},
    examples::{self, ADAPTER, DEVICE},
    model::{AudioRoute, Bluetooth, LaunchState, Snapshot},
    params::{
        AdapterChanges, AdapterOperation, AdapterOperationParams, AdapterUpdate, DeviceOperation,
        DeviceOperationParams, DevicePolicyChange, DevicePolicyUpdate, FileAnswer,
        ManagementChange, PairingAnswer, RequestParams, SendFile as SendFileParams, SetDefault,
        SetPowered, SetProfile, StartScan as StartScanParams, StopScan as StopScanParams,
    },
    refusals::{NoRequest, NoScan, NoSound, NotBegun, NotOpened, NotSent, Trouble},
    requests::{
        File, FileService, FileState, Operation, Prompts, Requests, Scan, ScanState, ScansStopped,
        Stage,
    },
};

const READ: MethodPolicy =
    MethodPolicy::new(ExecutionMode::Read, Sensitivity::SensitiveRead, "bluetooth");
const EFFECT: MethodPolicy =
    MethodPolicy::new(ExecutionMode::Effect, Sensitivity::Effect, "bluetooth");
/// What takes its turn after an operation on the same device. Pairing waits for a person.
const IN_TURN: MethodPolicy = MethodPolicy {
    ack_budget_ms: 180_000,
    ..EFFECT
};
/// A person types a password.
const WITH_A_PERSON: MethodPolicy = IN_TURN;
const OPERATION: MethodPolicy =
    MethodPolicy::new(ExecutionMode::Operation, Sensitivity::Effect, "bluetooth");

/// What a change answers with: the state after it. `None`: it was made, and the state could
/// not be read. [`Changed`] has it as soon as it can be.
pub type After = Option<Snapshot>;

/// What became of each setting of an [`AdapterUpdate`]. That there is an answer does not say
/// that any of them was written.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AdapterUpdated {
    /// In the order in which they are written.
    pub outcomes: Vec<Outcome>,
    pub after: After,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Outcome {
    pub setting: AdapterOperation,
    pub state: OutcomeState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum OutcomeState {
    Applied,
    /// It was refused, or its answer was lost. It may have been written.
    Unknown(crate::refusals::Fault),
    /// One before it did not end well.
    NotAttempted,
}

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [crate::BtDaemon];
    table: 0;
    methods {
        /// The radio, the adapters, the devices and the policies.
        GetSnapshot {
            name: "bluetooth.snapshot", params: (), result: Bluetooth,
            handler: snapshot, policy: READ, example: (),
            result_example: examples::bluetooth(),
        }
        Power {
            name: "bluetooth.setPowered", params: SetPowered, result: After, refuses: Trouble,
            handler: set_powered, policy: EFFECT,
            example: SetPowered { adapter_key: None, powered: true },
            result_example: Some(examples::snapshot()),
        }
        /// Answers when an adapter searches. What is found is in the state.
        StartScan {
            name: "bluetooth.scan", params: StartScanParams, result: Scan, refuses: NoScan,
            then: ScanProgress, handler: start_scan, policy: OPERATION,
            example: StartScanParams { adapter_key: Some(ADAPTER.into()), ..Default::default() },
            result_example: examples::scan(ScanState::Searching),
        }
        /// Gives the searches as they ended. An adapter goes on while another search needs it.
        /// If BlueZ refuses, all of them go on and can be stopped again.
        StopScan {
            name: "bluetooth.scan.stop", params: StopScanParams, result: ScansStopped,
            refuses: NoRequest, handler: stop_scan, policy: EFFECT,
            example: StopScanParams { request_id: Some("scan-1".into()) },
            result_example: examples::scans_stopped(),
        }
        OperateAdapter {
            name: "bluetooth.adapter.operation", params: AdapterOperationParams, result: After,
            refuses: Trouble, handler: adapter_operation, policy: EFFECT,
            example: AdapterOperationParams {
                key: ADAPTER.into(),
                operation: AdapterOperation::SetDiscoverable(true),
            },
        }
        /// Writes one setting after the other, and stops at the first that does not end well.
        /// Nothing is undone and nothing is written twice. It goes on when the caller goes
        /// away, and not when the daemon does.
        UpdateAdapter {
            name: "bluetooth.adapter.update", params: AdapterUpdate, result: AdapterUpdated,
            handler: adapter_update, policy: EFFECT,
            example: AdapterUpdate {
                key: ADAPTER.into(),
                changes: AdapterChanges {
                    alias: Some("Computer".into()),
                    discoverable_timeout: Some(120),
                    pairable_timeout: Some(0),
                },
            },
            result_example: examples::adapter_updated(),
        }
        /// What the daemon does by itself with every device.
        UpdateManagement {
            name: "bluetooth.management.update", params: ManagementChange, result: After,
            refuses: Trouble, handler: management_update, policy: EFFECT,
            example: ManagementChange {
                launch_state: Some(LaunchState::Remember),
                reconnect_on_resume: Some(true),
                trust_after_pair: Some(true),
                preferred_adapter_key: Some(ADAPTER.into()),
                show_blocked_devices: Some(false),
                show_recent_devices: Some(false),
            },
        }
        /// The same for one device that is paired. Another one is not remembered, and its policy
        /// would be lost: that is refused as `NotPaired`.
        UpdateDevicePolicy {
            name: "bluetooth.device.policy.update", params: DevicePolicyUpdate, result: After,
            refuses: Trouble, handler: device_policy_update, policy: IN_TURN,
            example: DevicePolicyUpdate {
                key: DEVICE.into(),
                changes: DevicePolicyChange {
                    reconnect_on_resume: Some(Some(true)),
                    power_on_connect: Some(Some(true)),
                    wait_for_services: Some(Some(true)),
                    fast_pair_controls_enabled: Some(Some(true)),
                    audio_route_on_connect: Some(Some(AudioRoute::Keep)),
                    preferred_audio_profile_key: Some(None),
                },
            },
        }
        /// Answers when the operation is accepted. There is one at a time for each device.
        OperateDevice {
            name: "bluetooth.device.operation", params: DeviceOperationParams, result: Operation,
            refuses: NotBegun, then: OperationProgress,
            handler: device_operation, policy: OPERATION,
            example: DeviceOperationParams {
                key: DEVICE.into(),
                operation: DeviceOperation::Connect {
                    power_on: Some(true), trust: false, wait_for_services: Some(true),
                },
            },
            result_example: examples::operation(Stage::Queued),
        }
        /// Reads, and begins nothing.
        OperationStatus {
            name: "bluetooth.operation.status", params: RequestParams, result: Operation,
            refuses: NoRequest, handler: operation_status, policy: READ,
            example: RequestParams { request_id: "operation-example".into() },
        }
        /// Answers when the operation has stopped. What it has done is not undone. A second one
        /// while it stops waits for the same end; once it has ended, it is `NotKnown`.
        CancelOperation {
            name: "bluetooth.operation.cancel", params: RequestParams, result: Operation,
            refuses: NoRequest, handler: cancel_operation, policy: EFFECT,
            example: RequestParams { request_id: "operation-example".into() },
            result_example: examples::operation(Stage::Cancelled),
        }
        /// An answer to one of the [`PairingPrompts`]. The first one counts.
        AnswerPairing {
            name: "bluetooth.pairing.respond", params: PairingAnswer, result: (),
            refuses: NoRequest, handler: pairing_respond, policy: EFFECT,
            example: PairingAnswer {
                request_id: "pairing-1".into(),
                accept: true,
                value: Some(Secret::new("made up".into())),
            },
        }
        /// Brings up the window in which the keyring asks its owner for the password, and
        /// answers when the keyring is open. Only for a person who has asked for that: the
        /// daemon never does it by itself. It does not see the password. Whoever calls while the
        /// window is there waits for the same one.
        OpenKeyring {
            name: "bluetooth.keyring.open", params: (), result: (), refuses: NotOpened,
            handler: open_keyring, policy: WITH_A_PERSON, example: (),
        }
        /// Asks `obexd`, and so starts it.
        GetFileService {
            name: "bluetooth.obex.snapshot", params: (), result: FileService,
            handler: file_service, policy: READ, example: (),
            result_example: FileService { available: true, asks: false },
        }
        /// Answers when the device has taken the connection, or at once if something else is being
        /// done with it: the file is `Waiting` then, and `Files` says what becomes of it.
        SendFile {
            name: "bluetooth.obex.send", params: SendFileParams, result: File, refuses: NotSent,
            then: FileProgress, handler: send_file,
            policy: MethodPolicy { ack_budget_ms: IN_TURN.ack_budget_ms, ..OPERATION },
            example: SendFileParams { device_key: DEVICE.into(), path: "/selected/file".into() },
            result_example: examples::file(FileState::Queued),
        }
        /// Tells `obexd` to stop a file: one that was sent on this connection, or one that comes
        /// in. Its end is in the state.
        CancelFile {
            name: "bluetooth.obex.cancel", params: RequestParams, result: (), refuses: NoRequest,
            handler: cancel_file, policy: EFFECT,
            example: RequestParams { request_id: "obex-transfer-1".into() },
        }
        /// May a file come in?
        AnswerFile {
            name: "bluetooth.obex.respond", params: FileAnswer, result: (), refuses: NoRequest,
            handler: answer_file, policy: EFFECT,
            example: FileAnswer { request_id: "obex-incoming-1".into(), accept: true },
        }
        /// The devices as PipeWire has them, with their profiles and endpoints.
        GetAudio {
            name: "bluetooth.audio.snapshot", params: (), result: Sound,
            handler: audio_snapshot, policy: READ, example: (),
            result_example: examples::sound(),
        }
        SetAudioProfile {
            name: "bluetooth.audio.setProfile", params: SetProfile, result: ProfileSet,
            refuses: NoSound, handler: audio_set_profile, policy: IN_TURN,
            example: SetProfile {
                device_key: DEVICE.into(),
                profile_key: "audio-profile-opaque".into(),
                remember: true,
            },
            result_example: ProfileSet { remembered: Some(true), devices: None },
        }
        /// Makes an endpoint the one that all sound uses.
        SetAudioDefault {
            name: "bluetooth.audio.setDefault", params: SetDefault, result: DefaultSet,
            refuses: NoSound, handler: audio_set_default, policy: IN_TURN,
            example: SetDefault {
                device_key: DEVICE.into(),
                endpoint_key: "audio-endpoint-opaque".into(),
            },
            result_example: examples::default_set(),
        }
        /// All that is under way, for who does not watch. That something is not in it says
        /// nothing of what became of it.
        GetRequests {
            name: "bluetooth.requests.snapshot", params: (), result: Requests,
            handler: requests, policy: READ, example: (),
            result_example: examples::requests(),
        }
    }
    streams {
        Changed {
            name: "bluetooth.changed", state: Bluetooth, handler: changed,
            example: examples::bluetooth(),
        }
        AudioChanged {
            name: "bluetooth.audio.changed", state: Sound, handler: audio_changed,
            example: examples::sound(),
        }
        PairingPrompts {
            name: "pairing.request", state: Prompts, handler: pairing_prompts,
            example: examples::prompts(),
        }
        /// The searches of everybody that go on, and the last ones that ended.
        Scans {
            name: "bluetooth.scans", state: Vec<Scan>, handler: scans,
            example: vec![examples::scan(ScanState::Searching)],
        }
        /// The same for files that are sent or come in.
        Files {
            name: "bluetooth.obex.transfers", state: Vec<File>, handler: files,
            example: vec![examples::file(FileState::Active)],
        }
        /// One operation that was begun on this connection, from how it is now to its end. The
        /// part of this and of the next two is its `request_id`.
        OperationProgress {
            name: "bluetooth.operation", part: String, part_example: "operation-example".into(),
            state: Operation, refuses: NoRequest, handler: operation_progress,
            example: examples::operation(Stage::Connecting),
        }
        /// One search that was begun on this connection.
        ScanProgress {
            name: "bluetooth.scan.progress", part: String, part_example: "scan-1".into(),
            state: Scan, refuses: NoRequest, handler: scan_progress,
            example: examples::scan(ScanState::Completed),
        }
        /// One file that is sent on this connection.
        FileProgress {
            name: "bluetooth.obex.transfer", part: String,
            part_example: "obex-transfer-1".into(), state: File, refuses: NoRequest,
            handler: file_progress, example: examples::file(FileState::Completed),
        }
    }
}
