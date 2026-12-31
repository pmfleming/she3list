//! Sleep API effects and publication stay together, independent of desktop controls.
use crate::{
    protocol::{
        Refusal,
        sleep_wire::{failed, publish},
    },
    sleep, sleep_policy,
    state::StateStore,
};
use bar_api::{
    NoParams,
    power::sleep::{
        self as wire, Accepted, Action, CriticalPolicy, IdleRequest, KeepAwakeRequest,
        PowerSleepState, SleepPolicy, SleepPolicyState,
    },
    replies::ErrorCode,
};

pub(super) struct SleepApi<'a>(pub(super) &'a StateStore);

impl SleepApi<'_> {
    async fn perform(&self, action: Action) -> Result<Accepted, Refusal> {
        let result = sleep::perform(action.as_str()).await;
        self.accept(result, ErrorCode::PowerSleepOperationFailed, Some(action))
            .await
    }

    async fn accept(
        &self,
        result: anyhow::Result<PowerSleepState>,
        code: ErrorCode,
        action: Option<Action>,
    ) -> Result<Accepted, Refusal> {
        Ok(publish(self.0, result.map_err(failed(code))?, action).await)
    }
}

impl wire::Handler for SleepApi<'_> {
    type Error = Refusal;

    async fn lock(&self, _: NoParams, _: Option<String>) -> Result<Accepted, Refusal> {
        self.perform(Action::Lock).await
    }

    async fn suspend(&self, _: NoParams, _: Option<String>) -> Result<Accepted, Refusal> {
        self.perform(Action::Suspend).await
    }

    async fn hibernate(&self, _: NoParams, _: Option<String>) -> Result<Accepted, Refusal> {
        self.perform(Action::Hibernate).await
    }

    async fn set_keep_awake(
        &self,
        request: KeepAwakeRequest,
        _: Option<String>,
    ) -> Result<Accepted, Refusal> {
        let result = sleep::set_keep_awake(request.enabled).await;
        self.accept(result, ErrorCode::KeepAwakeFailed, None).await
    }

    async fn set_policy(
        &self,
        policy: SleepPolicy,
        _: Option<String>,
    ) -> Result<SleepPolicyState, Refusal> {
        let result = sleep_policy::set(policy, self.0).await;
        result.map_err(failed(ErrorCode::SleepPolicyFailed))
    }

    async fn idle(&self, request: IdleRequest, _: Option<String>) -> Result<Accepted, Refusal> {
        let result = sleep_policy::idle_sleep(
            request.sleep_minutes,
            &request.generation,
            request.episode,
            self.0,
        )
        .await;
        self.accept(result, ErrorCode::AutomaticSleepFailed, None)
            .await
    }

    async fn cancel_critical(
        &self,
        _: NoParams,
        _: Option<String>,
    ) -> Result<SleepPolicyState, Refusal> {
        let result = sleep_policy::critical::cancel(self.0).await;
        result.map_err(failed(ErrorCode::CriticalBatteryCancelFailed))?;
        Ok(self.0.read(|s| s.sleep_policy.clone()).await)
    }

    async fn set_critical_policy(
        &self,
        policy: CriticalPolicy,
        _: Option<String>,
    ) -> Result<SleepPolicyState, Refusal> {
        let result = sleep_policy::critical::set_policy(policy, self.0).await;
        result.map_err(failed(ErrorCode::CriticalBatteryPolicyFailed))
    }
}
