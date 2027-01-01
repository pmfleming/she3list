//! To lock, to sleep and to stay awake, by hand and by itself.
use bar_api::power::sleep::{
    Accepted, Action, CriticalNotSet, CriticalPolicy, Handler, IdleRequest, KeepAwakeRequest,
    NotBegun, NotCancelled, PolicyNotSet, PowerSleepChanged, PowerSleepState, SleepPolicy,
    SleepPolicyChanged, SleepPolicyState,
};
use shelllist_daemon_core::socket::{Answer, Never};
use shelllist_daemon_tokio::frames::{Asker, States, refusal};

use super::PowerDaemon;
use crate::{sleep, sleep_policy, state::StateStore};

/// The store knows more of it than who read it: the operation, and the last resume.
async fn accept(
    store: &StateStore,
    read: anyhow::Result<PowerSleepState>,
    operation: Option<Action>,
) -> Answer<Accepted, NotBegun> {
    store.update_power_sleep(read.map_err(refusal)?).await;
    Ok(Accepted {
        power_sleep: store.published::<PowerSleepChanged>().await.state,
        operation,
    })
}

impl PowerDaemon {
    async fn perform(&self, action: Action) -> Answer<Accepted, NotBegun> {
        let state = sleep::perform(action.as_str()).await;
        accept(&self.state, state, Some(action)).await
    }

    async fn sleep_policy(&self) -> SleepPolicyState {
        self.state.published::<SleepPolicyChanged>().await.state
    }
}

impl Handler for PowerDaemon {
    type Caller = Asker;

    async fn lock(&self, (): (), _: Asker) -> Answer<Accepted, NotBegun> {
        self.perform(Action::Lock).await
    }

    async fn suspend(&self, (): (), _: Asker) -> Answer<Accepted, NotBegun> {
        self.perform(Action::Suspend).await
    }

    async fn hibernate(&self, (): (), _: Asker) -> Answer<Accepted, NotBegun> {
        self.perform(Action::Hibernate).await
    }

    async fn set_keep_awake(
        &self,
        request: KeepAwakeRequest,
        _: Asker,
    ) -> Answer<Accepted, NotBegun> {
        let state = sleep::set_keep_awake(request.enabled).await;
        accept(&self.state, state, None).await
    }

    async fn set_policy(
        &self,
        policy: SleepPolicy,
        _: Asker,
    ) -> Answer<SleepPolicyState, PolicyNotSet> {
        let set = sleep_policy::set(policy, &self.state).await;
        set.map_err(refusal)?;
        Ok(self.sleep_policy().await)
    }

    async fn idle(&self, request: IdleRequest, _: Asker) -> Answer<Accepted, NotBegun> {
        let (minutes, generation) = (request.sleep_minutes, &request.generation);
        let state = sleep_policy::idle_sleep(minutes, generation, request.episode, &self.state);
        accept(&self.state, state.await, None).await
    }

    async fn cancel_critical(&self, (): (), _: Asker) -> Answer<SleepPolicyState, NotCancelled> {
        let cancelled = sleep_policy::critical::cancel(&self.state).await;
        cancelled.map_err(refusal)?;
        Ok(self.sleep_policy().await)
    }

    async fn set_critical_policy(
        &self,
        policy: CriticalPolicy,
        _: Asker,
    ) -> Answer<SleepPolicyState, CriticalNotSet> {
        let set = sleep_policy::critical::set_policy(policy, &self.state).await;
        set.map_err(refusal)?;
        Ok(self.sleep_policy().await)
    }

    async fn power_sleep_changed(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<States<PowerSleepChanged>, Never> {
        self.state.watch().await
    }

    async fn sleep_policy_changed(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<States<SleepPolicyChanged>, Never> {
        self.state.watch().await
    }
}

#[cfg(test)]
mod tests {
    use bar_api::power::sleep::SleepOperation;

    use super::*;

    /// What a monitor observed of the capabilities does not undo what the store knows of the
    /// operation and of the last resume.
    #[tokio::test]
    async fn an_accepted_sleep_keeps_its_operation() {
        let store = StateStore::default();
        store.record_resume().await;
        let accepted = SleepOperation {
            id: 3,
            action: "suspend".into(),
            phase: "accepted".into(),
            ..Default::default()
        };
        store.record_sleep_operation(accepted.clone()).await;
        let observed = PowerSleepState {
            available: true,
            can_suspend: "yes".into(),
            ..Default::default()
        };
        let answer = accept(&store, Ok(observed), Some(Action::Suspend)).await;
        let answer = answer.unwrap();
        assert_eq!(answer.operation, Some(Action::Suspend));
        assert_eq!(answer.power_sleep.operation, accepted);
        assert_eq!(answer.power_sleep.resume_generation, 1);
        assert_eq!(answer.power_sleep.can_suspend, "yes");
    }
}
