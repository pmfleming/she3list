//! Places: the saved cities, where the computer is, and its time zone.
use std::sync::Arc;

use bar_api::activity::{
    ActivityChanged,
    location::{
        Add, ControlRequest, Handler, LocationControl, ManualRequest, NotLocated, NotSaved,
        NotSearched, Place, Remove, Saved, Search, TimezoneChanged,
    },
};
use shelllist_daemon_core::socket::{Answer, Never};
use shelllist_daemon_tokio::frames::{Asker, States};

use super::ActivityDaemon;
use crate::{
    activity::{place_search, refusal::refused},
    timezone::{self, Intent},
};

impl ActivityDaemon {
    async fn saved(&self, id: String) -> Saved {
        let activity = self.state.published::<ActivityChanged>().await.state;
        Saved { id, activity }
    }

    async fn control(
        &self,
        request: ControlRequest,
        intent: Intent,
    ) -> Answer<LocationControl, NotLocated> {
        let state = self.state.clone();
        self.work
            .change(async move { timezone::control_location(&state, request, intent).await })
            .await
    }
}

impl Handler for ActivityDaemon {
    type Caller = Asker;

    async fn search_locations(&self, search: Search, _: Asker) -> Answer<Vec<Place>, NotSearched> {
        place_search::search(&search.query).await.map_err(refused)
    }

    async fn add_location(&self, new: Add, _: Asker) -> Answer<Saved, NotSaved> {
        let activity = Arc::clone(&self.activity);
        let id = self
            .work
            .change(async move { activity.add_city(new.place, new.revision).await });
        Ok(self.saved(id.await?).await)
    }

    async fn remove_location(&self, old: Remove, _: Asker) -> Answer<Saved, NotSaved> {
        let activity = Arc::clone(&self.activity);
        let id = self.work.change(async move {
            activity.remove_city(&old.id, old.revision).await?;
            Ok(old.id)
        });
        Ok(self.saved(id.await?).await)
    }

    async fn location_status(&self, (): (), _: Asker) -> Answer<LocationControl, NotLocated> {
        timezone::control_status().await.map_err(refused)
    }

    async fn set_manual_location(
        &self,
        request: ManualRequest,
        _: Asker,
    ) -> Answer<LocationControl, NotLocated> {
        let control = ControlRequest {
            request_id: request.request_id,
            revision: request.revision,
        };
        self.control(control, Intent::Manual(request.place)).await
    }

    async fn return_to_automatic_location(
        &self,
        request: ControlRequest,
        _: Asker,
    ) -> Answer<LocationControl, NotLocated> {
        self.control(request, Intent::Automatic).await
    }

    async fn detect_location(
        &self,
        request: ControlRequest,
        _: Asker,
    ) -> Answer<LocationControl, NotLocated> {
        self.control(request, Intent::Detect).await
    }

    async fn resume_location(
        &self,
        request: ControlRequest,
        _: Asker,
    ) -> Answer<LocationControl, NotLocated> {
        self.control(request, Intent::Resume).await
    }

    async fn timezone_changed(&self, (): (), _: Asker) -> Answer<States<TimezoneChanged>, Never> {
        self.state.watch().await
    }
}
