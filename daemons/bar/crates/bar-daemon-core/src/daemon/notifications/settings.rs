//! When the notifications are quiet.
use std::sync::Arc;

use bar_api::notifications::settings::{
    DndRequest, Handler, NotSet, NotificationState, NotificationsChanged, PolicyRequest,
    ReadingRequest, SettingsPatch, SharingRequest,
};
use shelllist_daemon_core::socket::{Answer, Never};
use shelllist_daemon_tokio::frames::{Asker, States};

use super::NotificationDaemon;

impl Handler for NotificationDaemon {
    type Caller = Asker;

    async fn toggle_dnd(&self, (): (), _: Asker) -> Answer<Option<bool>, Never> {
        let notifications = Arc::clone(&self.notifications);
        let toggle = async move { notifications.toggle_dnd().await };
        self.work.change(toggle).await
    }

    async fn set_dnd(&self, dnd: DndRequest, _: Asker) -> Answer<NotificationState, NotSet> {
        self.change(|engine| async move { engine.set_dnd(dnd.enabled, dnd.until_unix_ms).await })
            .await
    }

    async fn set_app_policy(
        &self,
        of: PolicyRequest,
        _: Asker,
    ) -> Answer<NotificationState, NotSet> {
        self.change(|engine| async move { engine.set_app_policy(of.app_key, of.policy).await })
            .await
    }

    async fn set_settings(
        &self,
        patch: SettingsPatch,
        _: Asker,
    ) -> Answer<NotificationState, NotSet> {
        self.change(|engine| async move { engine.set_settings(patch).await })
            .await
    }

    async fn snooze_sharing(
        &self,
        request: SharingRequest,
        _: Asker,
    ) -> Answer<NotificationState, NotSet> {
        self.change(|engine| async move {
            let SharingRequest { generation, pause } = request;
            engine.snooze_sharing(generation, pause).await
        })
        .await
    }

    async fn set_reading(&self, request: ReadingRequest, _: Asker) -> Answer<(), NotSet> {
        self.change(|engine| async move {
            let ReadingRequest { monitor, reading } = request;
            engine.set_reading(monitor, reading).await
        })
        .await
    }

    async fn notifications_changed(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<States<NotificationsChanged>, Never> {
        self.state.watch().await
    }
}
