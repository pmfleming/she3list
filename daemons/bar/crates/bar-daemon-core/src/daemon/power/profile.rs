//! The power profile.
use bar_api::power::profile::{
    EnabledRequest, Handler, NotSet, PowerProfileChanged, PowerProfileState, ProfileActionRequest,
    ProfileRequest,
};
use shelllist_daemon_core::socket::{Answer, Never};
use shelllist_daemon_tokio::frames::{Asker, States, refusal};

use super::PowerDaemon;
use crate::power;

impl PowerDaemon {
    /// The state that everybody is told, once it has what was just read.
    async fn profile(
        &self,
        read: anyhow::Result<PowerProfileState>,
    ) -> Answer<PowerProfileState, NotSet> {
        let state = read.map_err(refusal)?;
        self.state.update_power_profile(state).await;
        Ok(self.state.published::<PowerProfileChanged>().await.state)
    }
}

impl Handler for PowerDaemon {
    type Caller = Asker;

    async fn set_profile(
        &self,
        request: ProfileRequest,
        _: Asker,
    ) -> Answer<PowerProfileState, NotSet> {
        let battery = self.state.read(|s| s.battery.clone()).await;
        self.profile(power::set_profile(&request.profile, &battery).await)
            .await
    }

    async fn resume_automatic(&self, (): (), _: Asker) -> Answer<PowerProfileState, NotSet> {
        let battery = self.state.read(|s| s.battery.clone()).await;
        self.profile(power::resume_automatic(&battery).await).await
    }

    async fn set_battery_aware(
        &self,
        request: EnabledRequest,
        _: Asker,
    ) -> Answer<PowerProfileState, NotSet> {
        self.profile(power::set_battery_aware(request.enabled).await)
            .await
    }

    async fn set_action_enabled(
        &self,
        request: ProfileActionRequest,
        _: Asker,
    ) -> Answer<PowerProfileState, NotSet> {
        self.profile(power::set_action_enabled(&request.action, request.enabled).await)
            .await
    }

    async fn power_profile_changed(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<States<PowerProfileChanged>, Never> {
        self.state.watch().await
    }
}
