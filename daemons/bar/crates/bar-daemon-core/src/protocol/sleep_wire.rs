//! Sleep replies. Publishing must retain the store-owned operation and resume generation.
use super::Refusal;
use crate::state::StateStore;
use bar_api::{
    power::sleep::{Accepted, Action, PowerSleepState},
    replies::ErrorCode,
};

/// Has the whole chain of causes in its message.
pub(crate) fn failed(code: ErrorCode) -> impl FnOnce(anyhow::Error) -> Refusal {
    move |error| Refusal::new(code, format!("{error:#}"))
}

pub(crate) async fn publish(
    store: &StateStore,
    state: PowerSleepState,
    operation: Option<Action>,
) -> Accepted {
    store.update_power_sleep(state).await;
    let power_sleep = store.read(|s| s.power_sleep.clone()).await;
    Accepted {
        power_sleep,
        operation,
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, PowerSleepState, StateStore, publish};
    use bar_api::power::sleep::SleepOperation;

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
        let reply = publish(&store, observed, Some(Action::Suspend)).await;
        assert_eq!(reply.operation, Some(Action::Suspend));
        assert_eq!(reply.power_sleep.operation, accepted);
        assert_eq!(reply.power_sleep.resume_generation, 1);
        assert_eq!(reply.power_sleep.can_suspend, "yes");
    }
}
