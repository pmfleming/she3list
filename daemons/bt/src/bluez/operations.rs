//! Ordered device-operation effects, independently testable without D-Bus.
use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use serde_json::Value;

use super::{BluezAdapter, BluezBackend, BluezDevice, BluezResultExt, bluez_result};
use crate::management::DevicePolicy;
use crate::{
    audio::{PolicyMutationFailed, PolicyRequest},
    backend::{BackendErrorKind, DeviceOperation, OperationProgress, Params},
    fast_pair::FastPairBatteryProvider,
};

pub(super) struct Plan {
    operation: DeviceOperation,
    power_on: Option<bool>,
    route_audio: bool,
}

impl Plan {
    pub(super) fn new(
        operation: DeviceOperation,
        params: &Value,
        policy: &DevicePolicy,
    ) -> Result<Self> {
        let connects = matches!(operation, DeviceOperation::Pair | DeviceOperation::Connect);
        Ok(Self {
            operation,
            power_on: if connects {
                Some(
                    params
                        .optional_bool("power_on")?
                        .unwrap_or(policy.power_on_connect),
                )
            } else {
                None
            },
            route_audio: audio_route_required(connects, policy),
        })
    }
}

fn audio_route_required(connects: bool, policy: &DevicePolicy) -> bool {
    connects
        && (policy.audio_route_on_connect == "switch"
            || policy.preferred_audio_profile_key.is_some())
}

#[async_trait]
trait Effects: Sync {
    async fn ensure_powered(&self, power_on: bool) -> Result<()>;
    async fn revoke_credentials(&self) -> Result<()>;
    async fn run(&self, operation: DeviceOperation) -> Result<()>;
    async fn route_audio(&self) -> Result<()>;
}

// Failure or cancellation stops the sequence. Earlier hardware effects cannot
// be rolled back reliably; never report success or forget local state afterward.
async fn execute(effects: &impl Effects, plan: Plan) -> Result<()> {
    if let Some(power_on) = plan.power_on {
        effects.ensure_powered(power_on).await?;
    }
    if plan.operation == DeviceOperation::Remove {
        effects.revoke_credentials().await?;
    }
    effects.run(plan.operation).await?;
    if plan.route_audio {
        effects.route_audio().await?;
    }
    Ok(())
}

pub(super) struct DeviceEffects<'a> {
    pub backend: &'a BluezBackend,
    pub key: &'a str,
    pub adapter: &'a BluezAdapter,
    pub device: &'a BluezDevice,
    pub params: &'a Value,
    pub policy: &'a DevicePolicy,
    pub progress: &'a OperationProgress,
}

impl DeviceEffects<'_> {
    pub(super) async fn execute(&self, plan: Plan) -> Result<()> {
        execute(self, plan).await
    }
}

#[async_trait]
impl Effects for DeviceEffects<'_> {
    async fn ensure_powered(&self, power_on: bool) -> Result<()> {
        self.backend
            .ensure_operation_adapter_powered(self.adapter, power_on, self.progress)
            .await
    }

    async fn revoke_credentials(&self) -> Result<()> {
        // Revoke before BlueZ removal: persistence failure must leave Forget retryable.
        if let Some(provider) = &self.backend.fast_pair {
            let provider = std::sync::Arc::clone(provider);
            let key = self.key.to_owned();
            tokio::task::spawn_blocking(move || provider.forget_account_key(&key)).await??;
        }
        Ok(())
    }

    async fn run(&self, operation: DeviceOperation) -> Result<()> {
        if operation == DeviceOperation::SetNoiseControl
            && let Some(provider) = &self.backend.sony
            && provider
                .noise_control(self.device.address())
                .await
                .is_some()
        {
            return provider
                .set_noise_control(self.device.address(), self.params.require_string("mode")?)
                .await;
        }
        self.run_operation(operation).await
    }

    async fn route_audio(&self) -> Result<()> {
        (self.progress)("waiting-for-audio");
        let request = Arc::new(PolicyRequest {
            device_key: self.key.to_string(),
            adapter: self.device.adapter_name().to_owned(),
            address: self.device.address().to_string(),
            preferred_profile_key: self.policy.preferred_audio_profile_key.clone(),
            switch_output: self.policy.audio_route_on_connect == "switch",
        });
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let attempt = Arc::clone(&request);
            let result = tokio::task::spawn_blocking(move || attempt.apply())
                .await
                .context("Bluetooth audio policy task failed")?;
            match result {
                Ok(()) => return Ok(()),
                Err(error)
                    if error.downcast_ref::<PolicyMutationFailed>().is_none()
                        && tokio::time::Instant::now() < deadline =>
                {
                    tracing::debug!(%error, device_key = self.key, "Bluetooth audio policy is waiting for PipeWire");
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
                Err(error) => return Err(error.context("apply Bluetooth per-device audio policy")),
            }
        }
    }
}

impl DeviceEffects<'_> {
    fn fast_pair(&self) -> Option<&FastPairBatteryProvider> {
        self.backend.fast_pair.as_deref()
    }

    async fn run_operation(&self, operation: DeviceOperation) -> Result<()> {
        use DeviceOperation::{
            Connect, Disconnect, Pair, ProvisionFastPair, Remove, ResetAlias, SetAlias, SetBlocked,
            SetMultipoint, SetNoiseControl, SetTrusted, SetWakeAllowed,
        };
        match operation {
            Pair => self.pair().await,
            Connect => self.connect().await,
            Disconnect => disconnect_device(self.device, "disconnect Bluetooth device").await,
            Remove => self.remove().await,
            SetTrusted | SetBlocked | SetWakeAllowed | SetAlias | ResetAlias => {
                self.set_property(operation).await
            }
            ProvisionFastPair | SetMultipoint | SetNoiseControl => {
                self.fast_pair_control(operation).await
            }
        }
    }

    async fn pair(&self) -> Result<()> {
        let trust_after_pair = self
            .params
            .optional_bool("trust_after_pair")?
            .unwrap_or(self.policy.trust_after_pair);
        let public_key = self
            .params
            .optional_string("fast_pair_anti_spoofing_public_key")?;
        if public_key.is_some() && self.fast_pair().is_none() {
            bail!("Fast Pair provider is unavailable");
        }
        (self.progress)("pairing");
        operation_timeout(
            Duration::from_secs(75),
            "pair Bluetooth device",
            self.device.pair(),
        )
        .await?;
        if let Some(provider) = self.fast_pair() {
            provider
                .note_pairing(self.device.adapter_name(), self.device.address(), true)
                .await;
        }
        if trust_after_pair {
            (self.progress)("trusting");
            self.device
                .set_trusted(true)
                .await
                .backend_context("trust paired Bluetooth device")?;
        }
        if !bluez_result(
            self.device.is_connected().await,
            "read device connected state",
        )? {
            (self.progress)("connecting");
            connect_device(self.device, "connect paired Bluetooth device").await?;
        }
        if self.policy.wait_for_services {
            self.resolve_services().await;
        }
        self.provision_after_pair(public_key).await
    }

    async fn provision_after_pair(&self, public_key: Option<&str>) -> Result<()> {
        let Some(provider) = self.fast_pair() else {
            return Ok(());
        };
        if let Some(public_key) = public_key {
            provider
                .provision_account_key(self.adapter, self.device, public_key)
                .await?;
        } else if let Err(error) = provider.auto_provision(self.adapter, self.device).await {
            // Traditional pairing already succeeded. Optional Fast Pair support
            // must not misreport it as a failed Bluetooth bond.
            tracing::warn!(%error, "paired successfully, but automatic Fast Pair provisioning failed");
        }
        Ok(())
    }

    async fn connect(&self) -> Result<()> {
        if self.params.optional_bool("trust")?.unwrap_or(false)
            && bluez_result(
                self.device.is_paired().await,
                "read connect device pairing state",
            )?
            && !bluez_result(
                self.device.is_trusted().await,
                "read connect device trust state",
            )?
        {
            (self.progress)("trusting");
            self.device
                .set_trusted(true)
                .await
                .backend_context("trust Bluetooth device before connecting")?;
        }
        (self.progress)("connecting");
        connect_device(self.device, "connect Bluetooth device").await?;
        if self
            .params
            .optional_bool("wait_for_services")?
            .unwrap_or(self.policy.wait_for_services)
        {
            self.resolve_services().await;
        }
        Ok(())
    }

    async fn resolve_services(&self) {
        (self.progress)("resolving-services");
        let result = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                match self.device.is_services_resolved().await {
                    Ok(true) => return,
                    Ok(false) => tokio::time::sleep(Duration::from_millis(200)).await,
                    Err(error) => {
                        tracing::debug!(%error, "could not read Bluetooth service-resolution state");
                        return;
                    }
                }
            }
        })
        .await;
        if result.is_err() {
            tracing::debug!(
                "Bluetooth service resolution did not complete before the workflow deadline"
            );
        }
    }

    async fn remove(&self) -> Result<()> {
        if bluez_result(
            self.device.is_connected().await,
            "read device connected state",
        )? {
            disconnect_device(self.device, "disconnect Bluetooth device before removal").await?;
        }
        self.adapter
            .remove_device(self.device.address())
            .await
            .backend_context("remove Bluetooth device")
    }

    async fn set_property(&self, operation: DeviceOperation) -> Result<()> {
        let (device, params) = (self.device, self.params);
        match operation {
            DeviceOperation::SetTrusted => device
                .set_trusted(params.require_bool("trusted")?)
                .await
                .backend_context("set trusted state"),
            DeviceOperation::SetBlocked => device
                .set_blocked(params.require_bool("blocked")?)
                .await
                .backend_context("set blocked state"),
            DeviceOperation::SetWakeAllowed => device
                .set_wake_allowed(params.require_bool("wake_allowed")?)
                .await
                .backend_context("set wake permission"),
            DeviceOperation::SetAlias => device
                .set_alias(params.require_string("alias")?.to_string())
                .await
                .backend_context("set device alias"),
            DeviceOperation::ResetAlias => device
                .set_alias(String::new())
                .await
                .backend_context("reset device alias"),
            _ => bail!("invalid property operation group"),
        }
    }

    async fn fast_pair_control(&self, operation: DeviceOperation) -> Result<()> {
        let provider = self
            .fast_pair()
            .context("Fast Pair provider is unavailable")?;
        let (adapter, device, params) = (self.adapter, self.device, self.params);
        match operation {
            DeviceOperation::ProvisionFastPair => {
                match params.optional_string("anti_spoofing_public_key")? {
                    Some(key) => provider.provision_account_key(adapter, device, key).await,
                    None => provider.provision_from_catalog(adapter, device).await,
                }
            }
            DeviceOperation::SetMultipoint => {
                provider
                    .set_multipoint(device, params.require_bool("enabled")?)
                    .await
            }
            DeviceOperation::SetNoiseControl => {
                provider
                    .set_noise_control(device, params.require_string("mode")?)
                    .await
            }
            _ => bail!("invalid Fast Pair operation group"),
        }
    }
}

async fn connect_device(device: &BluezDevice, operation: &'static str) -> Result<()> {
    operation_timeout(Duration::from_secs(25), operation, async {
        match device.connect().await {
            Err(error) if error.kind == bluer::ErrorKind::AlreadyConnected => Ok(()),
            result => result,
        }
    })
    .await
}

async fn disconnect_device(device: &BluezDevice, operation: &'static str) -> Result<()> {
    operation_timeout(Duration::from_secs(12), operation, device.disconnect()).await
}

async fn operation_timeout<T>(
    duration: Duration,
    operation: &'static str,
    future: impl std::future::Future<Output = bluer::Result<T>>,
) -> Result<T> {
    let result = tokio::time::timeout(duration, future)
        .await
        .map_err(|_| BackendErrorKind::Timeout.error(format!("{operation} timed out")))?;
    bluez_result(result, operation)
}

#[cfg(test)]
mod tests {
    use super::{Effects, Plan, execute};
    use crate::{
        backend::{BackendError, BackendErrorKind, DeviceOperation},
        management::ManagementStore,
    };
    use anyhow::Result;
    use async_trait::async_trait;
    use futures::FutureExt;
    use serde_json::json;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Fake {
        calls: Mutex<Vec<&'static str>>,
        fail: Option<&'static str>,
        block: Option<&'static str>,
    }
    impl Fake {
        async fn call(&self, name: &'static str) -> Result<()> {
            self.calls.lock().unwrap().push(name);
            if self.block == Some(name) {
                std::future::pending::<()>().await;
            }
            if self.fail == Some(name) {
                return Err(BackendErrorKind::DeviceUnavailable.error("peer disappeared"));
            }
            Ok(())
        }
    }
    #[async_trait]
    impl Effects for Fake {
        async fn ensure_powered(&self, allowed: bool) -> Result<()> {
            self.call(if allowed { "power" } else { "check-power" })
                .await
        }
        async fn revoke_credentials(&self) -> Result<()> {
            self.call("revoke").await
        }
        async fn run(&self, _: DeviceOperation) -> Result<()> {
            self.call("operation").await
        }
        async fn route_audio(&self) -> Result<()> {
            self.call("audio").await
        }
    }
    #[tokio::test]
    async fn effects_follow_policy_and_stop_on_failure_or_cancellation() {
        let store = ManagementStore::in_memory();
        assert!(
            Plan::new(
                DeviceOperation::Pair,
                &json!({"power_on":"yes"}),
                &store.device_policy("peer")
            )
            .is_err()
        );
        for (op, params, policy, expected) in [
            (
                DeviceOperation::Pair,
                json!({}),
                json!({"audio_route_on_connect":"switch"}),
                vec!["power", "operation", "audio"],
            ),
            (
                DeviceOperation::Connect,
                json!({"power_on":false}),
                json!({}),
                vec!["check-power", "operation"],
            ),
            (
                DeviceOperation::Connect,
                json!({}),
                json!({"preferred_audio_profile_key":"opaque-profile"}),
                vec!["power", "operation", "audio"],
            ),
            (
                DeviceOperation::Remove,
                json!({}),
                json!({"audio_route_on_connect":"switch"}),
                vec!["revoke", "operation"],
            ),
            (
                DeviceOperation::Disconnect,
                json!({}),
                json!({}),
                vec!["operation"],
            ),
        ] {
            let policy = ManagementStore::in_memory()
                .update_device_policy("peer", &policy)
                .unwrap();
            let plan = || Plan::new(op, &params, &policy).unwrap();
            let successful = Fake::default();
            execute(&successful, plan()).await.unwrap();
            assert_eq!(*successful.calls.lock().unwrap(), expected);
            for (i, stage) in expected.iter().enumerate() {
                let fake = Fake {
                    fail: Some(stage),
                    ..Fake::default()
                };
                let error = execute(&fake, plan()).await.unwrap_err();
                assert_eq!(
                    error.downcast_ref::<BackendError>().unwrap().kind,
                    BackendErrorKind::DeviceUnavailable
                );
                assert_eq!(*fake.calls.lock().unwrap(), expected[..=i]);
                let cancelled = Fake {
                    block: Some(stage),
                    ..Fake::default()
                };
                assert!(execute(&cancelled, plan()).now_or_never().is_none());
                assert_eq!(*cancelled.calls.lock().unwrap(), expected[..=i]);
            }
        }
    }
}
