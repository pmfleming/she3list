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
