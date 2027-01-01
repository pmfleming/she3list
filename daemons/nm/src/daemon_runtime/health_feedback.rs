//! Per-consumer health feedback policy, before fan-out. No client wall clock,
//! reason table or second failure classifier is required in the frontend.
use crate::model::NetworkHealthEvent;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct HealthFeedback {
    last: HashMap<String, (String, Instant)>,
}
impl HealthFeedback {
    pub(super) fn drop_owner(&mut self, owner: &str) {
        self.last.remove(owner);
    }
    pub(super) fn project(
        &mut self,
        owner: &str,
        event: &NetworkHealthEvent,
        connecting: bool,
        now: Instant,
    ) -> NetworkHealthEvent {
        let mut event = event.clone();
        if !event.notification_recommended {
            return event;
        }
        let identity = [
            &event.device_path,
            &event.active_connection_path,
            &event.profile_path,
            &event.uuid,
            &event.id,
            &event.device_iface,
            &event.connection_type,
        ]
        .into_iter()
        .find_map(|name| name.as_deref().filter(|name| !name.is_empty()))
        .unwrap_or("network");
        let key = format!("{identity}|{}|{}", event.state_name, event.reason.name);
        let duplicate = self.last.get(owner).is_some_and(|(old, at)| {
            *old == key && now.saturating_duration_since(*at) < Duration::from_secs(3)
        });
        if connecting || duplicate {
            event.notification_recommended = false;
        } else {
            self.last.insert(owner.into(), (key, now));
        }
        event
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, HealthFeedback, Instant};
    use crate::test_support::messages::failed_health;
    #[test]
    fn suppresses_duplicates_and_owned_connects_without_suppressing_other_consumers() {
        let value = failed_health();
        let mut policy = HealthFeedback::default();
        let now = Instant::now();
        assert!(
            !policy
                .project("a", &value, true, now)
                .notification_recommended
        );
        assert!(
            policy
                .project("a", &value, false, now)
                .notification_recommended
        );
        assert!(
            !policy
                .project("a", &value, false, now + Duration::from_secs(2))
                .notification_recommended
        );
        assert!(
            policy
                .project("b", &value, false, now)
                .notification_recommended
        );
        assert!(
            policy
                .project("a", &value, false, now + Duration::from_secs(3))
                .notification_recommended
        );
        policy.drop_owner("a");
        assert!(
            policy
                .project("a", &value, false, now + Duration::from_secs(3))
                .notification_recommended
        );
        assert!(
            value.notification_recommended,
            "fan-out never mutates shared source events"
        );
    }
}
