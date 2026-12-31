//! The answers to the methods of `bt-api`.
use std::sync::Arc;

use bt_api::{
    Call, NAME,
    methods::{
        AnswerPairing, Handler, OperateAdapter, Power, Request, UpdateDevicePolicy,
        UpdateManagement,
    },
    model::Snapshot,
    params::{
        AdapterOperationParams, AdapterUpdate, DeviceOperationParams, DevicePolicyUpdate,
        ManagementChange, ObexAnswer, ObexSend, OperationStatusParams, PairingAnswer, Param,
        ScanParams, SetDefault, SetPowered, SetProfile,
    },
    replies::{
        AdapterReply, AudioChangeReply, AudioReply, ErrorCode, ObexAnswered, ObexCapabilities,
        PairingAnswered, Refusal, ScanReply, StateReply, answer,
    },
    requests::{Active, ObexEvent, OperationEvent, Requests},
};
use serde_json::Value;
use shelllist_daemon_core::CallError;

use super::{BluetoothDaemon, NAMELESS, audio, obex};
use crate::api::{self, Answer, adapter};

impl BluetoothDaemon {
    /// The reply to a call whose parameters came as text.
    pub(super) async fn answer_text(
        &self,
        method: &str,
        params: &str,
        owner: Option<&str>,
        connection: Option<&zbus::Connection>,
    ) -> Value {
        match serde_json::from_str(params) {
            Ok(params) => self.dispatch_call(method, params, owner, connection).await,
            Err(error) => {
                let message = format!("invalid params JSON: {error}");
                let refusal = Err(Refusal::new(ErrorCode::ValidationError, message));
                api::log(method, &refusal);
                answer(refusal)
            }
        }
    }

    /// `connection` is there when the caller is on the bus: then its requests end when it
    /// leaves the bus.
    pub(super) async fn dispatch_call(
        &self,
        method: &str,
        params: Value,
        owner: Option<&str>,
        connection: Option<&zbus::Connection>,
    ) -> Value {
        let caller = Caller {
            daemon: self,
            connection,
        };
        let reply = match Request::decode(method, params) {
            Ok(request) => request.dispatch(&caller, owner.map(str::to_owned)).await,
            Err(CallError::UnknownMethod) => Err(Refusal::new(
                ErrorCode::UnsupportedMethod,
                format!("Unsupported {NAME} method: {method}"),
            )),
            Err(CallError::Params(error)) => {
                // Whatever is wrong with an answer to a prompt, the prompt did not get it.
                let code = if method == AnswerPairing::NAME {
                    ErrorCode::PairingResponseRejected
                } else {
                    ErrorCode::ValidationError
                };
                Err(Refusal::new(code, error.to_string()))
            }
        };
        api::log(method, &reply);
        answer(reply)
    }
}

/// The daemon, for one call.
struct Caller<'a> {
    daemon: &'a BluetoothDaemon,
    connection: Option<&'a zbus::Connection>,
}

impl Caller<'_> {
    async fn watch(&self, owner: Option<&str>) {
        if let (Some(owner), Some(connection)) = (owner, self.connection) {
            self.daemon
                .watch_request_owner(connection, owner.to_owned())
                .await;
        }
    }
}

impl Handler for Caller<'_> {
    type Error = Refusal;

    async fn describe(&self, _: Value, _: Option<String>) -> Answer<Value> {
        Ok(bt_api::registry())
    }

    async fn snapshot(&self, _: Value, _: Option<String>) -> Answer<StateReply> {
        self.daemon.snapshots.borrow().answer()
    }

    async fn set_powered(
        &self,
        SetPowered {
            adapter_key,
            powered,
        }: SetPowered,
        _: Option<String>,
    ) -> Answer<Arc<Snapshot>> {
        let backend = &self.daemon.backend;
        let result = backend.set_powered(adapter_key.as_deref(), powered).await;
        api::changed(Power::NAME, result)
    }

    async fn scan(&self, params: ScanParams, owner: Option<String>) -> Answer<ScanReply> {
        let owner = owner.as_deref().unwrap_or(NAMELESS);
        let reply = self.daemon.scans.start(params, owner).await?;
        self.watch(Some(owner)).await;
        Ok(reply)
    }

    async fn adapter_operation(
        &self,
        params: AdapterOperationParams,
        _: Option<String>,
    ) -> Answer<Arc<Snapshot>> {
        let result = adapter::single(
            Arc::clone(&self.daemon.backend),
            &self.daemon.stopping,
            params,
        )
        .await;
        api::changed(OperateAdapter::NAME, result)
    }

    async fn adapter_update(
        &self,
        params: AdapterUpdate,
        _: Option<String>,
    ) -> Answer<AdapterReply> {
        adapter::update(
            Arc::clone(&self.daemon.backend),
            &self.daemon.stopping,
            params,
        )
        .await
    }

    async fn management_update(
        &self,
        change: Param<ManagementChange>,
        _: Option<String>,
    ) -> Answer<Arc<Snapshot>> {
        let result = self.daemon.backend.update_management(&change).await;
        api::changed(UpdateManagement::NAME, result)
    }

    async fn device_policy_update(
        &self,
        DevicePolicyUpdate { key, changes }: DevicePolicyUpdate,
        _: Option<String>,
    ) -> Answer<Arc<Snapshot>> {
        let backend = &self.daemon.backend;
        let result = backend.update_device_policy(&key, &changes).await;
        api::changed(UpdateDevicePolicy::NAME, result)
    }

    async fn obex_snapshot(&self, _: Value, _: Option<String>) -> Answer<ObexCapabilities> {
        Ok(self.daemon.obex.snapshot().await)
    }

    async fn obex_send(&self, params: ObexSend, owner: Option<String>) -> Answer<ObexEvent> {
        self.daemon.obex.outgoing.start_owned(params, owner).await
    }

    async fn obex_respond(&self, params: ObexAnswer, _: Option<String>) -> Answer<ObexAnswered> {
        obex::respond(&self.daemon.obex.incoming, params).await
    }

    async fn audio_snapshot(&self, _: Value, _: Option<String>) -> Answer<AudioReply> {
        self.daemon.audio_snapshots.borrow().answer()
    }

    async fn audio_set_profile(
        &self,
        params: SetProfile,
        _: Option<String>,
    ) -> Answer<AudioChangeReply> {
        let SetProfile {
            device_key,
            profile_key,
            remember,
        } = params;
        let persist = remember.then(|| {
            let backend = Arc::clone(&self.daemon.backend);
            let (device, profile) = (device_key.clone(), profile_key.clone());
            move || backend.remember_audio_profile(&device, &profile)
        });
        let pairing = &self.daemon.pairing;
        audio::apply_change(pairing, &device_key, &profile_key, audio::PROFILE, persist).await
    }

    async fn audio_set_default(
        &self,
        SetDefault {
            device_key,
            endpoint_key,
        }: SetDefault,
        _: Option<String>,
    ) -> Answer<AudioChangeReply> {
        let pairing = &self.daemon.pairing;
        let persist = None::<fn() -> anyhow::Result<()>>;
        audio::apply_change(pairing, &device_key, &endpoint_key, audio::DEFAULT, persist).await
    }

    async fn requests_snapshot(&self, _: Value, owner: Option<String>) -> Answer<Requests> {
        Ok(Requests {
            operations: self.daemon.operations.snapshot(owner.as_deref()).await,
            scans: self.daemon.scans.snapshot().await,
            pairing: Active {
                active: self.daemon.pairing.pending_events(),
            },
        })
    }

    async fn operation_status(
        &self,
        OperationStatusParams { request_id }: OperationStatusParams,
        owner: Option<String>,
    ) -> Answer<OperationEvent> {
        let operations = &self.daemon.operations;
        operations.status(&request_id, owner.as_deref()).await
    }

    async fn device_operation(
        &self,
        params: DeviceOperationParams,
        owner: Option<String>,
    ) -> Answer<OperationEvent> {
        let operations = &self.daemon.operations;
        let operation = operations.start_owned(params, owner.clone()).await?;
        self.watch(owner.as_deref()).await;
        Ok(operation)
    }

    async fn pairing_respond(
        &self,
        params: PairingAnswer,
        _: Option<String>,
    ) -> Answer<PairingAnswered> {
        match self.daemon.pairing.respond(&params) {
            Ok(accepted) => Ok(PairingAnswered { accepted }),
            Err(error) => Err(Refusal::new(
                ErrorCode::PairingResponseRejected,
                format!("{error:#}"),
            )),
        }
    }
}
